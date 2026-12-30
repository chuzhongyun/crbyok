use crbyok_server::{
    remote::access::WebGrant,
    secrets::MemoryVault,
    storage::{Store, WebBinding},
};
use sqlx::migrate::Migrator;
use std::{borrow::Cow, sync::Arc};

#[tokio::test]
async fn fresh_browser_store_is_disabled_roundtrips_and_revokes() {
    let dir = tempfile::tempdir().unwrap();
    let url = format!("sqlite://{}", dir.path().join("test.db").display());
    let vault = Arc::new(MemoryVault::default());
    let store = Store::connect_with_vault(&url, vault.clone())
        .await
        .unwrap();
    assert!(store.web_binding().await.unwrap().is_none());
    let b = WebBinding {
        id: "computer".into(),
        account: "account".into(),
        issuer: "issuer".into(),
        origin: "origin".into(),
        desktop: "key".into(),
        label: "test".into(),
        root: [4; 32],
        epoch: 1,
        proof: vec![1; 64],
        state: "pending".into(),
        grant: WebGrant {
            roots: ["/a".into()].into(),
            ..Default::default()
        },
        version: 1,
    };
    store.begin_web_binding(&b).await.unwrap();
    assert!(store.begin_web_binding(&b).await.is_err());
    assert_eq!(store.web_binding().await.unwrap().unwrap(), b);
    assert!(!store.pause_web(false).await.unwrap());
    store.confirm_web_binding(&b.id).await.unwrap();
    assert!(store
        .change_web_policy(&b.id, 1, &Default::default())
        .await
        .is_err());
    assert!(store.change_web_policy(&b.id, 1, &b.grant).await.unwrap());
    assert!(!store.change_web_policy(&b.id, 1, &b.grant).await.unwrap());
    assert!(store.pause_web(true).await.unwrap());
    drop(store);
    let store = Store::connect_with_vault(&url, vault).await.unwrap();
    let row = store.web_binding().await.unwrap().unwrap();
    assert_eq!(row.state, "paused");
    assert_eq!(row.version, 3);
    store.retire_web_binding(&b.id, true).await.unwrap();
    assert_eq!(
        store.pending_web_revocations().await.unwrap(),
        vec![(b.id, b.origin)]
    );
    assert!(store.web_binding().await.unwrap().is_none());
}

#[tokio::test]
async fn upgrade_nine_preserves_native_rows() {
    let pool = sqlx::SqlitePool::connect("sqlite::memory:").await.unwrap();
    let all = sqlx::migrate!("./migrations/config");
    let nine = Migrator {
        migrations: Cow::Owned(all.iter().filter(|m| m.version <= 9).cloned().collect()),
        ..Migrator::DEFAULT
    };
    nine.run(&pool).await.unwrap();
    sqlx::query("INSERT INTO remote_devices(device_id,name,platform,paired_at_ms,last_seen_ms,created_at_ms,updated_at_ms) VALUES('phone','Synthetic','ios',1,2,3,4)").execute(&pool).await.unwrap();
    all.run(&pool).await.unwrap();
    let row:(String,String,String,i64,i64,i64,i64)=sqlx::query_as("SELECT device_id,name,platform,paired_at_ms,last_seen_ms,created_at_ms,updated_at_ms FROM remote_devices").fetch_one(&pool).await.unwrap();
    assert_eq!(
        row,
        ("phone".into(), "Synthetic".into(), "ios".into(), 1, 2, 3, 4)
    );
    let count: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM remote_web_binding")
        .fetch_one(&pool)
        .await
        .unwrap();
    assert_eq!(count, 0);
}
#[tokio::test]
async fn upgrade_ten_drops_invitations_and_consent() {
    let pool = sqlx::SqlitePool::connect("sqlite::memory:").await.unwrap();
    let all = sqlx::migrate!("./migrations/config");
    let ten = Migrator {
        migrations: Cow::Owned(all.iter().filter(|m| m.version <= 10).cloned().collect()),
        ..Migrator::DEFAULT
    };
    ten.run(&pool).await.unwrap();
    sqlx::query("INSERT INTO service_settings(setting_key,value_json,updated_at_ms) VALUES ('remote_web_origin','null',1)").execute(&pool).await.unwrap();
    all.run(&pool).await.unwrap();
    for q in [
        "SELECT count(*) FROM service_settings WHERE setting_key='remote_web_origin'",
        "SELECT count(*) FROM sqlite_master WHERE name='remote_web_devices'",
        "SELECT count(*) FROM remote_web_binding",
    ] {
        assert_eq!(
            sqlx::query_scalar::<_, i64>(q)
                .fetch_one(&pool)
                .await
                .unwrap(),
            0
        );
    }
}
