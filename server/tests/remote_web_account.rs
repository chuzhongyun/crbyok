use remote_web_crypto::{generate_keypair, Handshake};
#[test]
fn verification_code_is_bound_to_a_completed_handshake() {
    let (sk, pk) = generate_keypair().unwrap();
    let (other, other_pk) = generate_keypair().unwrap();
    let mut previous = None;
    for _ in 0..2 {
        let mut browser = Handshake::new(true, &sk, b"route").unwrap();
        let mut desktop = Handshake::new(false, &other, b"route").unwrap();
        assert!(desktop.verification_code().is_err());
        desktop.read(&browser.write(&[]).unwrap()).unwrap();
        browser.read(&desktop.write(&[]).unwrap()).unwrap();
        assert_eq!(browser.peer().unwrap(), other_pk);
        desktop.read(&browser.write(&[]).unwrap()).unwrap();
        assert_eq!(desktop.peer().unwrap(), pk);
        let code = desktop.verification_code().unwrap();
        assert_eq!(browser.verification_code().unwrap(), code);
        assert_ne!(previous.as_ref(), Some(&code));
        previous = Some(code);
        assert!(desktop.finish(&[0; 32]).is_err());
    }
}

mod web_remote;
// Each TLS fixture installs a unique origin and CA in this test process.
static WEB_ENV: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());

use futures_util::StreamExt;
use tokio::time::{timeout, Duration};
#[tokio::test]
async fn account_reconnect_restart_and_revoke() {
    let _env = WEB_ENV.lock().await;
    let h = web_remote::Harness::start().await;
    let (sk, _) = generate_keypair().unwrap();
    let cred = h.grant(&sk, false).await;
    let mut b = h.resume(&sk, &cred).await;
    b.view().await;
    let connections = h.service.web_status().await.unwrap().connections;
    assert_eq!(connections.len(), 1);
    h.service.disconnect_browser(Some(&connections[0].id)).await;
    // The subscription may already have queued events before the local stop.
    // Distinguish their binary chunk header from the encrypted terminal reply.
    timeout(Duration::from_secs(2), async {
        loop {
            let bytes = b.socket.next().await.unwrap().unwrap().into_data();
            let frame = b.transport.read(&bytes).unwrap();
            if frame.starts_with(b"{") {
                assert_eq!(
                    serde_json::from_slice::<serde_json::Value>(&frame).unwrap(),
                    serde_json::json!({"kind":"disconnected","protocol":2})
                );
                break;
            }
            assert_eq!(&frame[4..12], &1u64.to_be_bytes());
            assert!(
                serde_json::from_slice::<serde_json::Value>(&frame[12..]).unwrap()["ev"]
                    .is_string()
            );
        }
    })
    .await
    .unwrap();
    assert!(!matches!(
        timeout(Duration::from_secs(3), b.socket.next())
            .await
            .unwrap(),
        Some(Ok(tokio_tungstenite::tungstenite::Message::Binary(_)))
    ));
    h.service.shutdown().await;
    h.service.reconcile_on_startup().await;
    let mut b = h.resume(&sk, &cred).await;
    assert!(b.call(1, "state", serde_json::json!({})).await["r"]["sessions"].is_array());
    h.cloud
        .db
        .revoke(&cred.session, web_account::revocation::Revoke::Logout)
        .await
        .unwrap();
    b.expect_revoked().await;
    assert!(h.cloud.db.challenge(&cred.session).await.is_err());
    h.service.shutdown().await;
}
#[tokio::test]
async fn gateway_replacement_preserves_binding_and_paused_state() {
    let _env = WEB_ENV.lock().await;
    let mut h = web_remote::Harness::start().await;
    let (sk, _) = generate_keypair().unwrap();
    let cred = h.grant(&sk, false).await;
    let mut b = h.resume(&sk, &cred).await;
    b.view().await;
    h.restart_gateway().await;
    let _ = timeout(Duration::from_secs(3), b.socket.next())
        .await
        .unwrap();
    let mut fresh = h.resume(&sk, &cred).await;
    fresh.view().await;
    h.service.set_web_enabled(false, false).await.unwrap();
    h.service.shutdown().await;
    h.service.reconcile_on_startup().await;
    let status = h.service.web_status().await.unwrap();
    assert!(!status.enabled && !status.gateway_online && status.connections.is_empty());
    assert_eq!(status.binding.unwrap().state, "paused");
    h.service.unbind_web().await.unwrap();
    assert!(h.service.web_status().await.unwrap().binding.is_none());
    h.service.shutdown().await;
}

#[tokio::test]
async fn frozen_account_disconnects_but_retains_paused_computer_for_recovery() {
    let _env = WEB_ENV.lock().await;
    let h = web_remote::Harness::start().await;
    let (sk, _) = generate_keypair().unwrap();
    let credentials = h.grant(&sk, false).await;
    let mut browser = h.resume(&sk, &credentials).await;
    let binding = h.service.web_status().await.unwrap().binding.unwrap().id;
    let user = &h.cloud.user;
    h.cloud
        .db
        .freeze(&user.issuer, &user.subject, "reset-event")
        .await
        .unwrap();
    browser.expect_revoked().await;
    timeout(Duration::from_secs(10), async {
        loop {
            let status = h.service.web_status().await.unwrap();
            let b = status.binding.unwrap();
            assert_eq!(binding, b.id);
            if b.state == "paused" {
                assert!(!status.enabled && !status.gateway_online);
                break;
            }
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
    })
    .await
    .unwrap();
    h.service.shutdown().await;
}
