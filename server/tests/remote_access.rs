use crbyok_server::remote::access::{Access, WebGrant};

#[test]
fn web_permissions_are_explicit_and_do_not_change_native_operations() {
    let mut grant = WebGrant::default();
    grant.roots.insert("/work".into());
    let read = Access::Web(grant.clone());
    for method in ["state", "history", "open", "read", "diff", "watchOutput"] {
        assert!(read.permits(method));
    }
    for method in [
        "send",
        "sendWithImages",
        "answer",
        "stop",
        "undo",
        "keep",
        "launchCursor",
        "unpair",
        "openInIde",
        "unknown",
    ] {
        assert!(!read.permits(method));
    }
    grant.messages = true;
    let send = Access::Web(grant);
    assert!(send.permits("send") && !send.permits("undo") && !send.permits("answer"));
    assert!(Access::Native.permits("openInIde"));
    assert!(send.covers(&["/work".into()]));
    assert!(!send.covers(&[]));
    assert!(!send.covers(&["/work".into(), "/secret".into()]));
    assert!(!send.covers(&["/work-other".into()]));
}

#[test]
fn snapshots_exclude_closed_unknown_and_mixed_workspaces() {
    use serde_json::json;
    let access = Access::Web(WebGrant {
        roots: ["/a".into(), "/closed".into()].into(),
        ..Default::default()
    });
    let sessions = [vec!["/a"],vec!["/a","/b"],vec![],vec!["/closed"]].into_iter().enumerate().map(|(id,roots)|json!({
        "session_id":id.to_string(),"workspace_paths":roots,"client":"cursor","state":"idle","title":"chat",
        "updated_at_ms":1,"pinned":false,"archived":false,"tasks":[],"hydrated":true
    })).collect::<Vec<_>>();
    let mut state:remote_protocol::LinkStateSnapshot = serde_json::from_value(json!({
        "sessions":sessions, "workspaces":[{"path":"/a","name":"A"},{"path":"/b","name":"B"}],"models":[]
    })).unwrap();
    let original = state.clone();
    access.filter(&mut state);
    assert_eq!(state.sessions.len(), 1);
    assert_eq!(state.sessions[0].session_id, "0");
    assert_eq!(state.workspaces.len(), 1);
    let mut native = original.clone();
    Access::Native.filter(&mut native);
    assert_eq!(native, original);
}
