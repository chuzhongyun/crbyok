use remote_web_crypto::device::{public, Device, Recovery, Role, Trust};
use sqlx::{postgres::PgConnectOptions, PgPool};
use uuid::Uuid;
use web_account::{
    auth::Subject,
    revocation::Revoke,
    store::{Challenge, Enrollment, Machine, Store},
};

fn user(subject: &str) -> Subject {
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_secs() as i64;
    Subject {
        issuer: "https://fixture.invalid".into(),
        subject: subject.into(),
        auth_time: now,
        expires: now + 300,
    }
}

fn device(c: Challenge, root: u8, key: u8, role: Role) -> Enrollment {
    let kit = Recovery::create(*c.account_id.as_bytes(), c.epoch as u64, &[root; 32]);
    let d = Device {
        trust: kit.trust(),
        id: *c.id.as_bytes(),
        role,
        noise: [key; 32],
        signing: public(&[key; 32]),
    };
    Enrollment {
        id: c.id,
        label: "Test".into(),
        root: d.trust.root,
        epoch: c.epoch,
        noise: d.noise,
        signing: d.signing,
        proof: kit.sign(&d).unwrap().to_vec(),
        response: d.respond(&[key; 32], &c.nonce).unwrap().to_vec(),
    }
}
fn machine(c: Challenge, root: u8, key: u8) -> Machine {
    Machine {
        device: device(c, root, key, Role::Desktop),
        credential: [key; 32],
        revoke: [key + 1; 32],
    }
}
#[tokio::test]
async fn isolated_account_lifecycle() {
    let path = std::env::var("ACCOUNT_TEST_SOCKET").expect("use test-account-stack.sh account");
    let opts = PgConnectOptions::new()
        .socket(&path)
        .port(5453)
        .username("account_test")
        .database("postgres");
    let db = Store::migrate(PgPool::connect_with(opts).await.unwrap())
        .await
        .unwrap();
    let a = user("first");
    let b = user("second");
    let token = db.login(&a, true).await.unwrap();
    let s = db.session(&token).await.unwrap();
    let other = db
        .session(&db.login(&b, false).await.unwrap())
        .await
        .unwrap();
    assert_ne!(s.account_id, other.account_id);
    let x = machine(db.pending(&a).await.unwrap(), 1, 10);
    let y = machine(db.pending(&a).await.unwrap(), 2, 20);
    let (l, r) = tokio::join!(db.confirm(&a, &x), db.confirm(&a, &y));
    assert_ne!(l.is_ok(), r.is_ok());
    let (winner, root) = if l.is_ok() { (x, 1) } else { (y, 2) };
    let id = winner.device.id;
    db.confirm(&a, &winner).await.unwrap();
    assert_eq!(db.list(&s, "computers").await.unwrap().len(), 1);
    assert!(db.list(&other, "computers").await.unwrap().is_empty());
    assert!(db.revoke(&other, Revoke::Computer(id)).await.is_err());
    assert!(db.unlink(id, &winner.credential).await.is_err());
    db.rotate(id, &winner.credential, &[55; 32]).await.unwrap();
    db.rotate(id, &winner.credential, &[55; 32]).await.unwrap();
    assert!(db.rotate(id, &winner.credential, &[56; 32]).await.is_err());
    assert!(db.reset_trust(&a, id, &winner.credential).await.is_err());
    assert!(db.reset_trust(&b, id, &[55; 32]).await.is_err());
    let mut d = device(db.challenge(&s).await.unwrap(), root, 30, Role::Browser);
    d.response[0] ^= 1;
    assert!(db.register(&s, &d).await.is_err());
    d.response[0] ^= 1;
    let new = db.register(&s, &d).await.unwrap();
    assert!(db.session(&token).await.is_err());
    assert!(db.register(&s, &d).await.is_err());
    let active = db.session(&new).await.unwrap();
    assert_eq!(active.browser_id, Some(d.id));
    assert!(db.revoke(&other, Revoke::Browser(d.id)).await.is_err());
    db.revoke(&active, Revoke::Sessions).await.unwrap();
    let renewed = db
        .session(&db.login(&a, true).await.unwrap())
        .await
        .unwrap();
    let challenge = db.challenge(&renewed).await.unwrap();
    let proof = Device {
        trust: Trust {
            account: *s.account_id.as_bytes(),
            epoch: 1,
            root: d.root,
        },
        id: *d.id.as_bytes(),
        role: Role::Browser,
        noise: d.noise,
        signing: d.signing,
    }
    .respond(&[30; 32], &challenge.nonce)
    .unwrap();
    let next = db
        .resume(&renewed, d.id, challenge.id, &proof)
        .await
        .unwrap();
    assert!(db
        .resume(&renewed, d.id, challenge.id, &proof)
        .await
        .is_err());
    let active = db.session(&next).await.unwrap();
    db.revoke(&active, Revoke::Logout).await.unwrap();
    assert!(db.session(&next).await.is_err());
    assert!(db.session(&new).await.is_err());
    let t = db.login(&a, true).await.unwrap();
    let again = db.session(&t).await.unwrap();
    let replay = device(db.challenge(&again).await.unwrap(), root, 30, Role::Browser);
    assert!(db.register(&again, &replay).await.is_err());
    db.unlink(id, &winner.revoke).await.unwrap();
    assert!(db.list(&again, "computers").await.unwrap().is_empty());
    db.freeze(&a.issuer, &a.subject, "one").await.unwrap();
    db.freeze(&a.issuer, &a.subject, "one").await.unwrap();
    assert!(db.session(&t).await.is_err());
    assert!(db.login(&a, false).await.is_err());
    db.revoke(&other, Revoke::Delete).await.unwrap();
    assert!(db.login(&b, false).await.is_err());
    // A frozen account needs both a fresh login and a still-bound machine.
    let mut frozen = user("recovery");
    let trusted = machine(db.pending(&frozen).await.unwrap(), 5, 64);
    let binding = trusted.device.id;
    db.confirm(&frozen, &trusted).await.unwrap();
    let old_token = db.login(&frozen, true).await.unwrap();
    db.freeze(&frozen.issuer, &frozen.subject, "password-change")
        .await
        .unwrap();
    assert!(db.session(&old_token).await.is_err());
    assert!(db
        .reset_trust(&frozen, binding, &trusted.credential)
        .await
        .is_err());
    frozen.auth_time += 2;
    assert!(db.reset_trust(&frozen, binding, &[0; 32]).await.is_err());
    db.reset_trust(&frozen, binding, &trusted.credential)
        .await
        .unwrap();
    db.freeze(&frozen.issuer, &frozen.subject, "password-change")
        .await
        .unwrap();
    let fresh = db.pending(&frozen).await.unwrap();
    assert_eq!(fresh.epoch, 2);
    assert!(fresh.root.is_none());
    assert!(db.confirm(&frozen, &trusted).await.is_err());
    assert!(db
        .reset_trust(&frozen, binding, &trusted.credential)
        .await
        .is_err());
    let replacement = user("new-subject-same-email");
    let t = db.login(&replacement, true).await.unwrap();
    let fresh = db.session(&t).await.unwrap();
    assert_ne!(fresh.account_id, other.account_id);
    assert!(db.list(&fresh, "computers").await.unwrap().is_empty());
    assert!(db
        .revoke(&fresh, Revoke::Computer(Uuid::new_v4()))
        .await
        .is_err());
    db.invalidate_restored_database().await.unwrap();
    assert!(db.session(&t).await.is_err());
}
