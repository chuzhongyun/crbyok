use remote_protocol::RpcMessage;
use serde_json::Value;

#[test]
fn v2_frames_round_trip() {
    let frames: Vec<Value> =
        serde_json::from_str(include_str!("../../../protocols/remote/fixtures/v2.json")).unwrap();
    for frame in frames {
        let msg: RpcMessage = serde_json::from_value(frame.clone()).unwrap();
        assert_eq!(serde_json::to_value(msg).unwrap(), frame);
    }
}
