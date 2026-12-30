use crbyok_server::remote::dispatch::WriteLocks;
#[test]
fn shared_write_guard_cannot_overlap_across_controllers() {
    let locks = WriteLocks::default();
    let other = locks.clone();
    let native = locks.acquire("chat").unwrap();
    assert!(other.acquire("chat").is_err());
    assert!(other.acquire("other").is_ok());
    drop(native);
    assert!(other.acquire("chat").is_ok());
}

#[test]
fn receipt_owners_are_distinct_across_transports_and_grants() {
    use crbyok_server::remote::dispatch::Controller;
    let web = Controller::Web("same".into(), 7);
    assert_ne!(web, Controller::Native("same".into()));
    assert_ne!(web, Controller::Web("same".into(), 8));
    assert_eq!(web, Controller::Web("same".into(), 7));
}
