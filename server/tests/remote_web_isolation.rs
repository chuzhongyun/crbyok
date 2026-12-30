pub mod web_remote;
use serde_json::json;
use std::time::Duration;

// AttachSession publishes conversation state and a separate text update.
// Hydration can finish before the throttled state/session pushes arrive.
// Consume and check those while the grant is still live. After the policy
// change even one application frame must fail expect_revoked.
async fn settle_subscription(browser: &mut web_remote::Browser) {
    while let Ok(msg) = tokio::time::timeout(Duration::from_millis(300), browser.read_msg()).await {
        assert!(matches!(msg["ev"].as_str(), Some("session" | "state")));
        assert!(!msg.to_string().contains("/synthetic/other"));
        if msg["ev"] == "session" {
            assert_eq!(msg["d"]["session_id"], "chat-0");
        }
    }
}

#[tokio::test]
async fn read_only_browser_cannot_escape_grant_or_inherit_phone_permissions() {
    tokio::time::timeout(Duration::from_secs(25), async {
        let h = web_remote::Harness::start().await;
        let (sk, _) = remote_web_crypto::generate_keypair().unwrap();
        // Policy changes retire the old controller version. A running
        // subscription from the original grant must stop before reconnecting.
        let original = h.grant(&sk, true).await;
        let mut writer = h.resume(&sk, &original).await;
        writer.view().await;
        settle_subscription(&mut writer).await;
        h.policy(&h.service, false).await;
        writer.expect_revoked().await;
        let credentials = original;
        let mut b = h.resume(&sk, &credentials).await;
        let state = b.call(1, "state", json!({})).await;
        assert_eq!(state["r"]["sessions"].as_array().unwrap().len(), 1);
        assert!(!state.to_string().contains("/synthetic/other"));
        let (p, _) = b.view().await;
        let mut hidden = p.clone();
        hidden["session"] = json!("chat-1");
        hidden["serial"] = json!(2);
        for (i, (method, params)) in [
            ("open", hidden.clone()),
            ("history", hidden.clone()),
            ("watchOutput", hidden),
            (
                "image",
                json!({"workspace":"/synthetic/other","path":"hidden.png"}),
            ),
            ("unpair", json!({})),
            ("launchCursor", json!({})),
            ("openInIde", p.clone()),
            ("send", p.clone()),
            ("receipt", json!({"operation":"unknown"})),
            ("answer", p.clone()),
            ("keep", p.clone()),
            ("stop", p.clone()),
            ("stopTask", p.clone()),
            ("organize", p.clone()),
            ("state", json!({"client":"other"})),
            ("unsupported", json!({})),
        ]
        .into_iter()
        .enumerate()
        {
            let response = b.call(i as u32 + 10, method, params).await;
            assert!(
                response["e"]["message"]
                    .as_str()
                    .unwrap()
                    .contains("not authorized"),
                "{method}: {response}"
            );
            assert!(!response.to_string().contains("/synthetic/other"));
        }
        assert!(h.actions.lock().unwrap().is_empty());
        settle_subscription(&mut b).await;
        h.cloud
            .db
            .revoke(
                &credentials.session,
                web_account::revocation::Revoke::Logout,
            )
            .await
            .unwrap();
        b.expect_revoked().await;
        tokio::time::timeout(Duration::from_secs(2), async {
            while !h.service.web_status().await.unwrap().connections.is_empty() {
                tokio::time::sleep(Duration::from_millis(50)).await
            }
        })
        .await
        .unwrap();
        h.service.shutdown().await;
    })
    .await
    .expect("grant isolation");
}
