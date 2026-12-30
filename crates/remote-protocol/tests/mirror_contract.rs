use remote_protocol::SessionMirrorClient;
use serde_json::{json, Value};

#[test]
fn replay_snapshot_append_clear_and_isolate_sessions() {
    let frames: Vec<Value> =
        serde_json::from_str(include_str!("../../../protocols/remote/fixtures/v2.json")).unwrap();
    let mut a = SessionMirrorClient::new("a".into());
    let mut b = SessionMirrorClient::new("b".into());
    for frame in &frames[3..] {
        let delta = serde_json::from_value(frame["d"].clone()).unwrap();
        assert!(b.apply_delta(delta).is_err());
        a.apply_delta(serde_json::from_value(frame["d"].clone()).unwrap())
            .unwrap();
        if frame["d"]["append"].is_object() {
            assert_eq!(a.active_turn_id.as_deref(), Some("t"));
        }
    }
    assert_eq!(a.active_turn_id, None);
    assert_eq!(a.items[0].text_field(), Some(("text", "hello world")));
    assert!(b.items.is_empty());
    assert!(a
        .apply_delta(serde_json::from_value(json!({"session_id":"a","start":2,"count":3})).unwrap())
        .is_err());
    assert_eq!(a.items.len(), 1);
}
