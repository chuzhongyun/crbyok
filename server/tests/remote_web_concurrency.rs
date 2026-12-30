pub mod web_remote;
use crbyok_server::storage::RemoteRelayMode;
use remote_link::{
    read_frame, write_frame, DeviceIdentity, LinkNode, LinkNodeConfig, PairingPayload,
    RelayModeConfig, LINK_PROTOCOL_VERSION,
};
use serde_json::{json, Value};
use std::time::Duration;
use tokio::io::{AsyncRead, AsyncWrite};

async fn phone(
    tx: &mut (impl AsyncWrite + Unpin),
    rx: &mut (impl AsyncRead + Unpin),
    id: u32,
    m: &str,
    p: Value,
) -> Value {
    let payload = serde_json::to_vec(&json!({"id":id,"m":m,"p":p})).unwrap();
    write_frame(tx, &payload).await.unwrap();
    loop {
        let bytes = read_frame(rx).await.unwrap().unwrap();
        let msg: Value = serde_json::from_slice(&bytes).unwrap();
        if msg["id"] == id {
            return msg;
        }
        assert!(msg["ev"].is_string());
    }
}

#[tokio::test]
async fn native_quic_and_web_share_a_write_lock_and_revision_but_not_lifetimes() {
    tokio::time::timeout(Duration::from_secs(35), exercise(false))
        .await
        .expect("native plus Web");
}
#[tokio::test]
async fn native_connection_and_pairing_survive_account_database_failure() {
    tokio::time::timeout(Duration::from_secs(35), exercise(true))
        .await
        .unwrap()
}
async fn exercise(outage: bool) {
    let mut h = web_remote::Harness::scenario(None, "native").await;
    h.service.set_web_enabled(false, false).await.unwrap();
    let mut settings = h.service.settings().await.unwrap();
    let port = std::net::UdpSocket::bind("127.0.0.1:0")
        .unwrap()
        .local_addr()
        .unwrap()
        .port();
    settings.enabled = true;
    settings.lan_discovery = false;
    settings.direct_udp_port = port;
    settings.relay_mode = RemoteRelayMode::Custom;
    // Only loopback hints. Never contact public discovery or a public relay.
    settings.custom_relay_url = h.origin.clone();
    h.service.update_settings(settings.clone()).await.unwrap();
    let node = LinkNode::bind(LinkNodeConfig {
        identity: DeviceIdentity::generate(),
        relay_mode: RelayModeConfig::DirectOnly {
            udp_port: 0,
            public_address: None,
        },
        preferred_udp_port: None,
    })
    .await
    .unwrap();
    let qr = h.service.start_pairing().await.unwrap();
    let invite = PairingPayload::from_uri(&qr.uri).unwrap();
    let conn = node
        .connect(
            invite.desktop_public_key().unwrap(),
            &[],
            &[format!("127.0.0.1:{port}")],
        )
        .await
        .unwrap();
    let (mut tx, mut rx) = conn.open_bi().await.unwrap();
    let hello=phone(&mut tx,&mut rx,1,"hello",json!({"version":LINK_PROTOCOL_VERSION,"token":invite.t,"name":"Test phone","platform":"ios"})).await;
    assert_eq!(hello["r"]["pairing"], true);
    assert_eq!(
        phone(&mut tx, &mut rx, 2, "confirm", json!({})).await["r"]["paired"],
        true
    );
    let state = phone(&mut tx, &mut rx, 3, "state", json!({})).await;
    assert_eq!(state["r"]["sessions"].as_array().unwrap().len(), 2);
    h.service.set_web_enabled(true, true).await.unwrap();
    let (sk, _) = remote_web_crypto::generate_keypair().unwrap();
    let creds = h.grant(&sk, true).await;
    let mut browser = h.resume(&sk, &creds).await;
    let (mut p, view) = browser.view().await;
    assert_eq!(p["epoch"], state["r"]["clients"][0]["epoch"]);
    let opened = phone(&mut tx, &mut rx, 4, "open", p.clone()).await;
    assert_eq!(opened["r"]["hydrated"], true, "{opened}");
    let row = view["file_changes"]
        .as_array()
        .unwrap()
        .iter()
        .find(|r| r["path"] == "empty.txt")
        .unwrap();
    p["targets"] = json!([{"path":"empty.txt","revision":row["revision"]}]);
    let undo = phone(&mut tx, &mut rx, 5, "undo", p.clone()).await;
    assert_eq!(undo["r"]["applied"], json!(["empty.txt"]), "{undo}");
    let conflict = browser.call(6, "keep", p.clone()).await;
    assert_eq!(
        conflict["r"]["conflicts"],
        json!(["empty.txt"]),
        "{conflict}"
    );
    assert!(
        std::fs::read(std::path::Path::new(&h.root).join("empty.txt"))
            .unwrap()
            .is_empty()
    );
    p["mode"] = json!("agent");
    p["client"] = json!("cursor");
    p["workspace"] = json!(h.root);
    p["text"] = json!("test message");
    p["operation"] = json!(uuid::Uuid::new_v4().to_string());
    browser.request(7, "send", p.clone()).await;
    while h.actions.lock().unwrap().is_empty() {
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    p["operation"] = json!(uuid::Uuid::new_v4().to_string());
    let busy = phone(&mut tx, &mut rx, 8, "send", p).await;
    assert!(busy["e"]["message"]
        .as_str()
        .unwrap()
        .contains("operation in progress"));
    h.resume_send.notify_one();
    assert!(browser.reply(7).await["r"]["turn_id"].is_string());
    assert_eq!(h.actions.lock().unwrap().len(), 1);
    h.stop_gateway();
    assert!(phone(&mut tx, &mut rx, 9, "state", json!({})).await["r"]["sessions"].is_array());
    h.service.set_web_enabled(false, false).await.unwrap();
    assert!(phone(&mut tx, &mut rx, 10, "state", json!({})).await["r"]["sessions"].is_array());
    h.restart_gateway().await;
    h.service.set_web_enabled(true, true).await.unwrap();
    let mut resumed = h.resume(&sk, &creds).await;
    if outage {
        h.cloud.db.0.close().await;
        resumed.expect_revoked().await;
        assert!(phone(&mut tx, &mut rx, 12, "state", json!({})).await["r"]["sessions"].is_array());
        let qr = h.service.start_pairing().await.unwrap();
        let second = LinkNode::bind(LinkNodeConfig {
            identity: DeviceIdentity::generate(),
            relay_mode: RelayModeConfig::DirectOnly {
                udp_port: 0,
                public_address: None,
            },
            preferred_udp_port: None,
        })
        .await
        .unwrap();

        let invite = PairingPayload::from_uri(&qr.uri).unwrap();
        let extra = second
            .connect(
                invite.desktop_public_key().unwrap(),
                &[],
                &[format!("127.0.0.1:{port}")],
            )
            .await
            .unwrap();
        let (mut extra_tx, mut extra_rx) = extra.open_bi().await.unwrap();
        let hello=phone(&mut extra_tx,&mut extra_rx,1,"hello",json!({"version":LINK_PROTOCOL_VERSION,"token":invite.t,"name":"Second phone","platform":"ios"})).await;
        assert_eq!(hello["r"]["pairing"], true);
        let paired = phone(&mut extra_tx, &mut extra_rx, 2, "confirm", json!({})).await;
        assert_eq!(paired["r"]["paired"], true);
        h.service.unbind_web().await.unwrap();
        assert!(phone(&mut tx, &mut rx, 13, "state", json!({})).await["r"]["sessions"].is_array());
        assert!(
            phone(&mut extra_tx, &mut extra_rx, 3, "state", json!({})).await["r"]["sessions"]
                .is_array()
        );
        extra.close(0, b"done");
        second.close().await;
        conn.close(0, b"done");
        node.close().await;
        h.service.shutdown().await;
        return;
    }
    conn.close(0, b"done");
    node.close().await;
    settings.enabled = false;
    h.service.update_settings(settings).await.unwrap();
    assert!(resumed.call(11, "state", json!({})).await["r"]["sessions"].is_array());
    h.service.shutdown().await;
}
