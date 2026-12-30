pub mod web_remote;
use serde_json::json;
use std::time::Duration;

#[tokio::test]
async fn encrypted_send_recovered_by_owner_without_replay_or_cross_device_receipts() {
    let _env = ENV.lock().await;
    tokio::time::timeout(Duration::from_secs(25), async {
        let h = web_remote::Harness::start().await;
        let (sk, _) = remote_web_crypto::generate_keypair().unwrap();
        let credentials = h.grant(&sk, true).await;
        let mut b = h.resume(&sk, &credentials).await;
        let (mut params, _) = b.view().await;
        let op = uuid::Uuid::new_v4().to_string();
        params["operation"] = json!(op);
        params["mode"] = json!("agent");
        params["client"] = json!("cursor");
        params["workspace"] = json!(h.root);
        params["text"] = json!("private-operation-fixture");
        let mut stale = params.clone();
        stale["epoch"] = json!(params["epoch"].as_u64().unwrap() + 1);
        assert!(b.call(3, "send", stale).await["e"].is_object());
        assert!(h.actions.lock().unwrap().is_empty());
        b.request(4, "send", params.clone()).await;
        // Simulate a lost reply, without dropping the request before dispatch.
        while h.actions.lock().unwrap().is_empty() {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        drop(b);
        let mut resumed = h.resume(&sk, &credentials).await;
        let query = json!({"operation":op});
        let receipt = resumed.call(5, "receipt", query.clone()).await;
        assert_eq!(receipt["r"]["turn_id"], op);
        resumed.view().await;
        let replay = resumed.call(6, "send", params).await;
        assert_eq!(replay["r"], receipt["r"]);
        let (other, _) = remote_web_crypto::generate_keypair().unwrap();
        let second = h.grant(&other, true).await;
        let mut peer = h.resume(&other, &second).await;
        assert_eq!(
            peer.call(7, "receipt", query).await["r"],
            json!({"unknown":true})
        );
        assert_eq!(h.actions.lock().unwrap().len(), 1);
        h.service.shutdown().await;
    })
    .await
    .expect("receipt recovery");
}

static ENV: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());
#[tokio::test]
async fn queue_and_interrupt_require_current_turn_and_idle_review() {
    let _env = ENV.lock().await;
    tokio::time::timeout(Duration::from_secs(20), queue())
        .await
        .unwrap();
}
async fn queue() {
    let h = web_remote::Harness::scenario(None, "queue").await;
    let (sk, _) = remote_web_crypto::generate_keypair().unwrap();
    let credentials = h.grant(&sk, true).await;
    let mut b = h.resume(&sk, &credentials).await;
    let (mut p, view) = b.view().await;
    let first = uuid::Uuid::new_v4().to_string();
    let next = uuid::Uuid::new_v4().to_string();
    p["text"] = json!("work");
    p["mode"] = json!("agent");
    for (id, op) in [(3, &first), (4, &next)] {
        p["operation"] = json!(op);
        assert_eq!(
            b.call(id, "send", p.clone()).await["r"]["turn_id"],
            op.as_str()
        );
    }
    let row = &view["file_changes"][0];
    p["targets"] = json!([{"path":row["path"],"revision":row["revision"]}]);
    let denied = b.call(5, "undo", p.clone()).await;
    assert!(denied["e"]["message"]
        .as_str()
        .unwrap()
        .contains("not ready for review"));
    p["turn_id"] = json!(next);
    assert!(b.call(6, "stop", p.clone()).await["e"].is_object());
    assert_eq!(b.call(7, "cancelQueued", p.clone()).await["r"]["ok"], true);
    assert!(b.call(8, "cancelQueued", p.clone()).await["e"].is_object());
    p["turn_id"] = json!(first);
    assert_eq!(b.call(9, "stop", p).await["r"]["ok"], true);
    let log = h.actions.lock().unwrap().clone();
    assert_eq!(log.len(), 4);
    assert_eq!(log[2]["cancel"], next);
    assert_eq!(log[3]["stop"], first);
    h.service.shutdown().await;
}

#[tokio::test]
async fn exactly_one_bound_approval_can_reach_the_ide() {
    let _env = ENV.lock().await;
    tokio::time::timeout(Duration::from_secs(20), approval())
        .await
        .unwrap();
}
async fn approval() {
    let h = web_remote::Harness::scenario(None, "approval").await;
    let (sk, _) = remote_web_crypto::generate_keypair().unwrap();
    let creds = h.grant(&sk, true).await;
    let mut b = h.resume(&sk, &creds).await;
    let (mut p, mut view) = b.view().await;
    while !view.to_string().contains("approval-one") {
        view = b.read_msg().await;
    }
    p["interaction_id"] = json!("approval-one");
    p["turn_id"] = json!("another-turn");
    p["verdict"] = json!({"kind":"approve"});
    assert!(b.call(3, "answer", p.clone()).await["e"].is_object());
    assert!(h.actions.lock().unwrap().is_empty());
    p["turn_id"] = json!("turn-one");
    assert_eq!(b.call(4, "answer", p.clone()).await["r"]["ok"], true);
    assert!(b.call(5, "answer", p).await["e"].is_object());
    assert_eq!(h.actions.lock().unwrap().len(), 1);
    h.service.shutdown().await;
}
