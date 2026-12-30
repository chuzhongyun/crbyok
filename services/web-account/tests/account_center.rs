use sqlx::{postgres::PgConnectOptions, PgPool};
use web_account::{account_center::Preferences, auth::Subject, store::Store};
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

#[tokio::test]
async fn owner_only() {
    let path = std::env::var("ACCOUNT_TEST_SOCKET").expect("use test-account-stack.sh account");
    let opts = PgConnectOptions::new()
        .socket(&path)
        .port(5453)
        .username("account_test")
        .database("postgres");
    let db = Store::migrate(PgPool::connect_with(opts).await.unwrap())
        .await
        .unwrap();

    let u = user("profile");
    let t = db.login(&u, true).await.unwrap();
    let s = db.session(&t).await.unwrap();
    let other = db.login(&u, false).await.unwrap();
    let stranger = db
        .session(&db.login(&user("stranger"), false).await.unwrap())
        .await
        .unwrap();
    let rows = db.list(&s, "sessions").await.unwrap();
    assert_eq!(rows.len(), 2);
    assert_eq!(rows[0]["current"], true);
    let id = serde_json::from_value(rows[1]["id"].clone()).unwrap();
    assert!(db.end_sessions(&stranger, Some(id)).await.is_err());
    assert!(db.session(&other).await.is_ok());
    assert!(!db.end_sessions(&s, Some(id)).await.unwrap());
    assert!(db.session(&other).await.is_err());
    assert!(serde_json::from_str::<Preferences>(r#"{"email":"wrong"}"#).is_err());
    db.preferences(
        &s,
        Preferences {
            nickname: Some("  test  ".into()),
            theme: Some("dark".into()),
            locale: Some("zh-CN".into()),
        },
    )
    .await
    .unwrap();
    use web_account::activity::Filter;
    sqlx::query("INSERT INTO security_events(account_id,kind,device_id) VALUES($1,'private_event',gen_random_uuid())").bind(s.account_id).execute(&db.0).await.unwrap();
    sqlx::query(
        "INSERT INTO security_events(account_id,kind) SELECT $1,'login' FROM generate_series(1,14)",
    )
    .bind(s.account_id)
    .execute(&db.0)
    .await
    .unwrap();
    let filter = |before| Filter {
        before,
        kind: Some("login".into()),
    };
    let events = db.activity(&s, filter(None)).await.unwrap();
    assert_eq!(events.len(), 13);
    let cursor = serde_json::from_value(events[11]["id"].clone()).unwrap();
    let next = db.activity(&s, filter(Some(cursor))).await.unwrap();
    assert_eq!(next[0], events[12]);
    assert!(db
        .activity(&stranger, filter(Some(cursor)))
        .await
        .unwrap()
        .is_empty());
    assert!(db.mark_read(&stranger, cursor).await.is_err());
    db.mark_read(&s, cursor).await.unwrap();
    assert_eq!(
        db.activity(&s, filter(None)).await.unwrap()[11]["read"],
        true
    );
    let data = db.export_personal(&s).await.unwrap();
    assert!(!data.to_string().contains("private_event"));
    assert_eq!(data["nickname"], "test");
    assert_eq!(data["theme"], "dark");
    assert!(data.get("account_id").is_none() && !data.to_string().contains(&t));
    assert_eq!(db.profile(&stranger).await.unwrap()["nickname"], "");
    let third = db.login(&u, false).await.unwrap();
    assert!(!db.end_sessions(&s, None).await.unwrap());
    assert!(db.session(&third).await.is_err());
    assert!(db.session(&t).await.is_ok());
    assert!(db
        .end_sessions(
            &s,
            Some(serde_json::from_value(rows[0]["id"].clone()).unwrap())
        )
        .await
        .unwrap());
    assert!(db.session(&t).await.is_err());
    assert!(db.export_personal(&s).await.is_err());

    for (name, history) in [
        ("never", Some(false)),
        ("unknown", None),
        ("prior", Some(true)),
    ] {
        let mut subject = user(name);
        let old = db.login(&subject, false).await.unwrap();
        let initial = db.session(&old).await.unwrap();
        if history != Some(false) {
            sqlx::query("UPDATE accounts SET ever_trusted=$1 WHERE id=$2")
                .bind(history)
                .bind(initial.account_id)
                .execute(&db.0)
                .await
                .unwrap();
        }
        db.freeze(&subject.issuer, &subject.subject, name)
            .await
            .unwrap();
        assert!(db.recover_empty(&subject).await.is_err());
        subject.auth_time += 2;
        assert_eq!(
            db.recover_empty(&subject).await.is_ok(),
            history == Some(false)
        );
        assert!(db.session(&old).await.is_err());
        assert!(db.recover_empty(&subject).await.is_err());
        subject.auth_time += 2;
        assert_eq!(
            db.login(&subject, false).await.is_ok(),
            history == Some(false)
        );
    }
}
