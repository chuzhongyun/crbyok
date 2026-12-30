//! Runs against a fresh, socket-only PostgreSQL cluster.
use sqlx::{postgres::PgConnectOptions, PgPool};
use uuid::Uuid;
use web_account::{auth::Subject, store::Store};
fn now() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_secs() as i64
}
#[tokio::test]
async fn privileged_role_cannot_query_device_data_or_alter_audit() {
    let path = std::env::var("ACCOUNT_TEST_SOCKET").expect("use test-account-stack.sh transport");
    let opts = PgConnectOptions::new()
        .socket(&path)
        .port(5453)
        .username("account_test")
        .database("postgres");
    let db = Store::migrate(PgPool::connect_with(opts.clone()).await.unwrap())
        .await
        .unwrap();
    sqlx::raw_sql("CREATE ROLE remote_console LOGIN; CREATE ROLE remote_directory LOGIN; CREATE ROLE remote_app; CREATE ROLE remote_cleanup;").execute(&db.0).await.unwrap();
    let grants = include_str!("../../../deploy/web-remote/scripts/console-roles.sql")
        .replace("DATABASE accounts", "DATABASE postgres");
    sqlx::raw_sql(&grants).execute(&db.0).await.unwrap();
    let console = PgPool::connect_with(opts.clone().username("remote_console"))
        .await
        .unwrap();
    for table in [
        "accounts",
        "bindings",
        "browsers",
        "web_sessions",
        "browser_requests",
        "browser_grants",
        "connections",
        "live_links",
        "security_events",
        "identity_events",
        "site.members",
    ] {
        let err = sqlx::query(&format!("SELECT * FROM {table}"))
            .execute(&console)
            .await
            .unwrap_err();
        assert_eq!(
            err.as_database_error().unwrap().code().as_deref(),
            Some("42501"),
            "{table}"
        );
    }
    for stmt in [
        "DELETE FROM site.audit",
        "UPDATE site.staff SET role='owner'",
        "CREATE TABLE site.rogue(x text)",
        "CREATE TABLE public.rogue(x text)",
        "UPDATE site.settings SET stopped=false",
        "UPDATE site.directory SET verified=true",
    ] {
        assert!(sqlx::query(stmt).execute(&console).await.is_err(), "{stmt}");
    }
    let issuer = "https://id.example/realms/test";
    let mut person = Subject {
        issuer: issuer.into(),
        subject: "unbound".into(),
        auth_time: now(),
        expires: now() + 300,
    };
    let directory = PgPool::connect_with(opts.username("remote_directory"))
        .await
        .unwrap();
    sqlx::query("INSERT INTO site.members(issuer,subject,email,verified,registered,snapshot) VALUES($1,$2,'user@example.test',true,now(),gen_random_uuid())").bind(issuer).bind(&person.subject).execute(&directory).await.unwrap();
    sqlx::query("UPDATE site.settings SET synced=now(),staff_synced=now()")
        .execute(&directory)
        .await
        .unwrap();
    let member: Uuid = sqlx::query_scalar("SELECT site.lookup('user@example.test')")
        .fetch_one(&console)
        .await
        .unwrap();
    let actor:Uuid=sqlx::query_scalar("INSERT INTO site.staff(issuer,subject,role) VALUES('staff','principal','owner') RETURNING ref").fetch_one(&db.0).await.unwrap();
    let view = || {
        sqlx::query_scalar::<_, serde_json::Value>(
            "SELECT to_jsonb(d) FROM site.directory d WHERE ref=$1",
        )
        .bind(member)
        .fetch_one(&console)
    };
    let before = view().await.unwrap();
    assert_eq!(before["masked"], "u***@example.test");
    assert_eq!(
        sqlx::query_scalar::<_, String>("SELECT site.reveal($1,$2,'appeal')")
            .bind(actor)
            .bind(member)
            .fetch_one(&console)
            .await
            .unwrap(),
        "user@example.test"
    );
    assert_eq!(
        sqlx::query_scalar::<_, i64>(
            "SELECT count(*) FROM site.audit WHERE actor=$1 AND action='email'"
        )
        .bind(actor)
        .fetch_one(&console)
        .await
        .unwrap(),
        1
    );
    let old = db.login(&person, true).await.unwrap();
    let s = db.session(&old).await.unwrap();
    for i in 0..100 {
        if i % 2 == 0 {
            sqlx::query("INSERT INTO bindings(id,account_id,trust_epoch,noise,signing,proof,label,credential_digest,revoke_digest,last_seen)
     VALUES(gen_random_uuid(),$1,1,$2,$2,$2||$2,'private',$2,$2,now())").bind(s.account_id).bind(Uuid::new_v4().as_bytes().repeat(2)).execute(&db.0).await.unwrap();
        } else {
            sqlx::query("DELETE FROM bindings WHERE account_id=$1")
                .bind(s.account_id)
                .execute(&db.0)
                .await
                .unwrap();
        }
        assert_eq!(view().await.unwrap(), before);
    }
    let command = |action: &'static str, version: i64| {
        sqlx::query("INSERT INTO site.requests(ref,staff,version,action,target,expected,reason,status) VALUES(gen_random_uuid(),$1,1,$2,$3,$4,'security','queued')").bind(actor).bind(action).bind(member).bind(version).execute(&console)
    };
    command("ban", 1).await.unwrap();
    assert!(db.consume_site_request().await.unwrap());
    assert_eq!(view().await.unwrap()["banned"], true);
    assert!(db.session(&old).await.is_err());
    assert!(db.challenge(&s).await.is_err());
    person.auth_time += 1;
    assert!(db.login(&person, true).await.is_err());
    assert!(db.pending(&person).await.is_err());
    db.freeze(issuer, &person.subject, "staff-test")
        .await
        .unwrap();
    command("unban", 1).await.unwrap();
    assert!(db.consume_site_request().await.unwrap());
    assert_eq!(view().await.unwrap()["banned"], true);
    command("unban", 2).await.unwrap();
    assert!(db.consume_site_request().await.unwrap());
    assert_eq!(view().await.unwrap()["banned"], false);
    assert!(db.session(&old).await.is_err());
    assert!(db.login(&person, true).await.is_err());
    person.auth_time += 2;
    db.recover_empty(&person).await.unwrap();
    person.auth_time += 2;
    assert!(db.login(&person, true).await.is_ok());
    let reviewer:Uuid=sqlx::query_scalar("INSERT INTO site.staff(issuer,subject,role) VALUES('staff','reviewer','admin') RETURNING ref").fetch_one(&db.0).await.unwrap();
    let pair=vec![member,sqlx::query_scalar("INSERT INTO site.members(issuer,subject,email,verified,registered,snapshot) VALUES($1,'new-member','second@example.test',true,now(),gen_random_uuid()) RETURNING ref").bind(issuer).fetch_one(&db.0).await.unwrap()];
    let batch = |ver: i64, expected: Vec<i64>, approver: Uuid| {
        sqlx::query_scalar::<_,Uuid>("INSERT INTO site.requests(ref,staff,version,action,expected,reason,subjects,revisions,status,reviewer,reviewer_version) VALUES(gen_random_uuid(),$1,1,'batch_ban',1,'security',$2,$3,'queued',$4,$5) RETURNING ref").bind(actor).bind(&pair).bind(expected).bind(approver).bind(ver).fetch_one(&console)
    };
    assert!(batch(1, vec![3, 1], actor).await.is_err());
    for (ver, expected, applied) in [
        (2, vec![3, 1], false),
        (1, vec![3, 4], false),
        (1, vec![3, 1], true),
    ] {
        let id = batch(ver, expected, reviewer).await.unwrap();
        assert!(db.consume_site_request().await.unwrap());
        assert_eq!(
            sqlx::query_scalar::<_, String>("SELECT status FROM site.requests WHERE ref=$1")
                .bind(id)
                .fetch_one(&console)
                .await
                .unwrap(),
            if applied { "applied" } else { "conflict" }
        );
        assert_eq!(view().await.unwrap()["banned"], applied);
    }
    let valid =
        sqlx::query_scalar::<_, bool>("SELECT site.manage_staff($1,$2,1,'disable','security')")
            .bind(actor)
            .bind(actor)
            .fetch_one(&console)
            .await
            .unwrap();
    assert!(!valid);
    sqlx::query("INSERT INTO site.invites(email,role,creator,creator_version,kind) VALUES('staff@example.test','support',$1,1,'invite')").bind(actor).execute(&console).await.unwrap();
    sqlx::query("UPDATE site.invites SET issuer='staff',subject='support',delivered=true")
        .execute(&directory)
        .await
        .unwrap();
    for (email, allowed) in [
        ("someone@example.test", false),
        ("staff@example.test", true),
        ("staff@example.test", false),
    ] {
        assert_eq!(
            sqlx::query_scalar::<_, bool>("SELECT site.activate('staff','support',$1,$2)")
                .bind(email)
                .bind(now())
                .fetch_one(&console)
                .await
                .unwrap(),
            allowed
        );
    }
    let support: Uuid = sqlx::query_scalar("SELECT ref FROM site.staff WHERE role='support'")
        .fetch_one(&console)
        .await
        .unwrap();
    assert!(sqlx::query_scalar::<_, bool>(
        "SELECT site.manage_staff($1,$2,1,'disable','security')"
    )
    .bind(actor)
    .bind(support)
    .fetch_one(&console)
    .await
    .unwrap());
    assert!(
        sqlx::query_scalar::<_, Option<String>>("SELECT site.active_role($1,1,$2)")
            .bind(support)
            .bind(now())
            .fetch_one(&console)
            .await
            .unwrap()
            .is_none()
    );
    command("unban", 4).await.unwrap();
    assert!(db.consume_site_request().await.unwrap());
    command("ban", 5).await.unwrap();
    sqlx::query("UPDATE site.staff SET enabled=false WHERE ref=$1")
        .bind(actor)
        .execute(&db.0)
        .await
        .unwrap();
    assert!(db.consume_site_request().await.unwrap());
    assert_eq!(view().await.unwrap()["banned"], false);
    assert!(!db.consume_site_request().await.unwrap());
}
