use remote_web_crypto::device::{public, Device, Recovery, Role, Trust};
use sqlx::{postgres::PgConnectOptions, PgPool};
use uuid::Uuid;
use web_account::{
    auth::Subject,
    enrollment::Applicant,
    store::{Challenge, Enrollment, Machine, Store},
    tickets::Request,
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
async fn isolated_browser_grants() {
    let path = std::env::var("ACCOUNT_TEST_SOCKET").expect("use test-account-stack.sh account");
    let opts = PgConnectOptions::new()
        .socket(&path)
        .port(5453)
        .username("account_test")
        .database("postgres");
    let db = Store::migrate(PgPool::connect_with(opts).await.unwrap())
        .await
        .unwrap();

    use remote_web_crypto::browser_grant::{Attempt, Grant};
    let u = user("grant-owner");
    let mut token = db.login(&u, true).await.unwrap();
    let mut s = db.session(&token).await.unwrap();
    let mut machines = Vec::new();
    for key in [151, 161] {
        let m = machine(db.pending(&u).await.unwrap(), 1, key);
        db.confirm(&u, &m).await.unwrap();
        let d = m.device;
        machines.push(Device {
            role: Role::Desktop,
            trust: Trust {
                root: d.root,
                account: *s.account_id.as_bytes(),
                epoch: d.epoch as u64,
            },
            id: *d.id.as_bytes(),
            noise: d.noise,
            signing: d.signing,
        });
    }
    sqlx::query("UPDATE bindings SET browser_grant_v1=true,last_seen=now(),generation=3 WHERE account_id=$1").bind(s.account_id).execute(&db.0).await.unwrap();
    let browser = Device {
        trust: machines[0].trust,
        role: Role::Browser,
        id: *Uuid::new_v4().as_bytes(),
        noise: [35; 32],
        signing: public(&[35; 32]),
    };
    let bid = Uuid::from_bytes(browser.id);
    let ids = [
        Uuid::from_bytes(machines[0].id),
        Uuid::from_bytes(machines[1].id),
    ];
    let mut links = Vec::new();
    for i in [0, 1, 0] {
        let applicant = Applicant {
            browser: bid,
            label: "test".into(),
            noise: browser.noise,
            signing: browser.signing,
        };
        let row = db.apply_browser(&s, ids[i], applicant).await.unwrap();
        let id: Uuid = serde_json::from_value(row["id"].clone()).unwrap();
        let desktop = machines[i];
        let a = Attempt {
            grant: Grant {
                browser,
                desktop,
                id: *id.as_bytes(),
            },
            nonce: serde_json::from_value(row["nonce"].clone()).unwrap(),
            policy: row["policy"].as_u64().unwrap(),
            generation: 3,
            expires_ms: row["expires_ms"].as_u64().unwrap(),
        };
        let seed = [if i == 0 { 151 } else { 161 }; 32];
        let proof = a.grant.sign(&seed).unwrap();
        let decision = a.decide(&seed, true).unwrap();
        assert!(db
            .decide_browser(&machines[1 - i], 3, id, true, &proof, &decision)
            .await
            .is_err());
        assert!(db
            .decide_browser(&desktop, 2, id, true, &proof, &decision)
            .await
            .is_err());
        db.decide_browser(&desktop, 3, id, true, &proof, &decision)
            .await
            .unwrap();
        assert!(db.finish_browser(&s, id, &[0; 64]).await.is_err());
        let response = browser.respond(&[35; 32], &a.commitment(true)).unwrap();
        let next = db.finish_browser(&s, id, &response).await.unwrap();
        assert!(db.session(&token).await.is_err());
        token = next;
        s = db.session(&token).await.unwrap();
        assert!(!s.global);
        assert!(db.finish_browser(&s, id, &response).await.is_err());
        if links.is_empty() {
            let c = db.challenge(&s).await.unwrap();
            assert!(db
                .connect(
                    &s,
                    ids[1],
                    Request {
                        direct: false,
                        challenge: c.id,
                        response: browser.respond(&[35; 32], &c.nonce).unwrap().to_vec()
                    }
                )
                .await
                .is_err());
        }
        let c = db.challenge(&s).await.unwrap();
        links.push(
            db.connect(
                &s,
                ids[i],
                Request {
                    direct: false,
                    challenge: c.id,
                    response: browser.respond(&[35; 32], &c.nonce).unwrap().to_vec(),
                },
            )
            .await
            .unwrap(),
        );
        if links.len() == 2 {
            assert_eq!(
                sqlx::query_scalar::<_, i64>("SELECT count(*) FROM live_links WHERE browser_id=$1")
                    .bind(bid)
                    .fetch_one(&db.0)
                    .await
                    .unwrap(),
                2
            );
            db.revoke_grant(&s, bid, ids[0]).await.unwrap();
            assert!(db.claim(&s, links[0]).await.is_err());
        }
    }
    let live: Vec<Uuid> = sqlx::query_scalar("SELECT id FROM live_links WHERE browser_id=$1")
        .bind(bid)
        .fetch_all(&db.0)
        .await
        .unwrap();
    assert_eq!(live.len(), 2);
    assert!(live.contains(&links[1]) && live.contains(&links[2]) && !live.contains(&links[0]));
}
