//! Exercise actual app ownership in a separate, disposable process.
use crbyok_server::{storage::Store, App, Config};
use std::{
    fs,
    io::{Seek, SeekFrom, Write},
    process::Command,
};
use tokio_util::sync::CancellationToken;

#[test]
fn desktop_can_read_configuration_with_damaged_history() {
    let d = tempfile::tempdir().unwrap();
    let status = Command::new(std::env::current_exe().unwrap())
        .args(["--exact", "isolated_desktop"])
        .env("TEST_DESKTOP", "1")
        .env("CRBYOK_SECRET_VAULT", "memory")
        .env("CRBYOK_DATA_DIR", d.path())
        .env("HOME", d.path())
        .env("CFFIXED_USER_HOME", d.path())
        .env("CRBYOK_RUN_MODE", "standard")
        .status()
        .unwrap();
    assert!(status.success());
}

#[tokio::test]
async fn isolated_desktop() {
    if std::env::var_os("TEST_DESKTOP").is_none() {
        return;
    }
    let config = Config::desktop().unwrap();
    let history = crbyok_server::config::runtime_db_path().unwrap();
    fs::write(&history, [42; 4096]).unwrap();
    let app = App::prepare_desktop(config).await.unwrap();
    let listener = app.bind().await.unwrap();
    let base = format!(
        "http://{}/__byok-api__/api/v2",
        listener.local_addr().unwrap()
    );
    let session = app.mint_control_session();
    let shutdown = CancellationToken::new();
    let handle = tokio::spawn(app.serve_on(listener, shutdown.clone()));
    let client = reqwest::Client::builder()
        .no_proxy()
        .timeout(std::time::Duration::from_secs(4))
        .build()
        .unwrap();
    let get = |path: &str| {
        client
            .get(format!("{base}/{path}"))
            .header("x-byok-token", &session)
            .send()
    };
    for path in [
        "settings/sidebar-clients",
        "providers",
        "models",
        "plugins",
        "routing-groups",
    ] {
        assert_eq!(get(path).await.unwrap().status(), 200, "{path}");
    }
    let meta: serde_json::Value = get("meta").await.unwrap().json().await.unwrap();
    assert_eq!(meta["history_state"], "unavailable");
    assert_eq!(get("overview").await.unwrap().status(), 503);
    assert_eq!(
        client
            .post(format!("{base}/providers"))
            .header("x-byok-token", &session)
            .send()
            .await
            .unwrap()
            .status(),
        503
    );
    shutdown.cancel();
    handle.await.unwrap().unwrap();
    assert_eq!(fs::read(history).unwrap(), vec![42; 4096]);
}

#[tokio::test]
async fn isolated_owner() {
    if std::env::var_os("TEST_RUNTIME_OWNER").is_none() {
        return;
    }
    let app = App::new(Config::desktop().unwrap()).await.unwrap();
    assert!(App::new(Config::desktop().unwrap()).await.is_err());
    let db = app.store();
    assert!(!db.database_path().with_extension("sqlite3.clean").exists());
    let listener = app.bind().await.unwrap();
    let shutdown = CancellationToken::new();
    let stop = shutdown.clone();
    let handle = tokio::spawn(app.serve_on(listener, stop));
    tokio::time::sleep(std::time::Duration::from_millis(200)).await;
    if std::env::var_os("TEST_CRASH").is_some() {
        std::process::exit(42);
    }
    if std::env::var_os("TEST_AUDIT_FAILURE").is_some() {
        let mut conn = db.pool().acquire().await.unwrap();
        sqlx::query("PRAGMA foreign_keys=OFF")
            .execute(&mut *conn)
            .await
            .unwrap();
        sqlx::query("INSERT INTO conversation_leases VALUES('missing','missing','o',1,2)")
            .execute(&mut *conn)
            .await
            .unwrap();
        drop(conn);
        let err = tokio::time::timeout(std::time::Duration::from_secs(15), handle)
            .await
            .unwrap()
            .unwrap()
            .unwrap_err();
        assert!(err.to_string().contains("integrity failure"));
        assert!(db.pool().is_closed());
        return;
    }
    shutdown.cancel();
    handle.await.unwrap().unwrap();
}

#[test]
fn clean_close_consumes_receipt_and_crash_invalidates_it() {
    let d = tempfile::tempdir().unwrap();
    let launch = |crash: bool| {
        let mut child = Command::new(std::env::current_exe().unwrap());
        child
            .args(["--exact", "isolated_owner"])
            .env("TEST_RUNTIME_OWNER", "1")
            .env("CRBYOK_SECRET_VAULT", "memory")
            .env("CRBYOK_DATA_DIR", d.path())
            .env("CRBYOK_CONTROL_TOKEN", uuid::Uuid::new_v4().to_string())
            .env("HOME", d.path())
            .env("CFFIXED_USER_HOME", d.path())
            .env("CRBYOK_RUN_MODE", "standard");
        if crash {
            child.env("TEST_CRASH", "1");
        }
        assert_eq!(
            child.status().unwrap().code(),
            Some(if crash { 42 } else { 0 })
        );
    };
    let marker = d.path().join("storage-v1/runtime/runtime.sqlite3.clean");
    let read = || serde_json::from_slice::<serde_json::Value>(&fs::read(&marker).unwrap()).unwrap();
    launch(false);
    let first = read();
    launch(false);
    assert_ne!(first["generation"], read()["generation"]);
    assert_eq!(first["checked_ms"], read()["checked_ms"]);
    launch(true);
    assert!(!marker.exists());
    launch(false);
    assert_ne!(first["checked_ms"], read()["checked_ms"]);
    fs::write(&marker, "{").unwrap();
    launch(false);
    let mut old = read();
    old["layout"] = 0.into();
    fs::write(&marker, old.to_string()).unwrap();
    launch(false);
    assert_ne!(old["checked_ms"], read()["checked_ms"]);
    let file = marker.with_extension("");
    let copy = file.with_extension("copy");
    fs::copy(&file, &copy).unwrap();
    let previous = read();
    fs::remove_file(&file).unwrap();
    fs::rename(copy, file).unwrap();
    launch(false);
    assert_ne!(previous["checked_ms"], read()["checked_ms"]);
    let mut due = read();
    due["checked_ms"] = (due["checked_ms"].as_i64().unwrap() - 48 * 3600_000).into();
    fs::write(&marker, due.to_string()).unwrap();
    let child = Command::new(std::env::current_exe().unwrap())
        .args(["--exact", "isolated_owner"])
        .env("TEST_RUNTIME_OWNER", "1")
        .env("TEST_AUDIT_FAILURE", "1")
        .env("CRBYOK_SECRET_VAULT", "memory")
        .env("CRBYOK_DATA_DIR", d.path())
        .env("CRBYOK_CONTROL_TOKEN", uuid::Uuid::new_v4().to_string())
        .env("HOME", d.path())
        .env("CFFIXED_USER_HOME", d.path())
        .env("CRBYOK_RUN_MODE", "standard")
        .status()
        .unwrap();
    assert!(child.success());
    assert!(!marker.exists());
}

#[tokio::test]
async fn rejects_corrupt_internal_page_foreign_key_and_migration_drift() {
    for kind in ["page", "foreign", "checksum", "id"] {
        let d = tempfile::tempdir().unwrap();
        let url = format!("sqlite://{}", d.path().join("db.sqlite3").display());
        let store = Store::connect(&url).await.unwrap();
        let path = store.database_path().to_owned();
        let page:i64=sqlx::query_scalar("SELECT (rootpage-1)*page_size FROM sqlite_master,pragma_page_size WHERE name='messages'").fetch_one(store.pool()).await.unwrap();
        let mut c = store.pool().acquire().await.unwrap();
        match kind {
            "foreign" => {
                sqlx::query("PRAGMA foreign_keys=OFF")
                    .execute(&mut *c)
                    .await
                    .unwrap();
                sqlx::query("INSERT INTO conversation_leases VALUES('x','r','o',1,2)")
                    .execute(&mut *c)
                    .await
                    .unwrap();
            }
            "checksum" => {
                sqlx::query("UPDATE _sqlx_migrations SET checksum=x'00' WHERE version=1")
                    .execute(&mut *c)
                    .await
                    .unwrap();
            }
            "id" => {
                sqlx::query("PRAGMA application_id=42")
                    .execute(&mut *c)
                    .await
                    .unwrap();
            }
            "page" => {
                // Corrupt the authoritative page. A pending WAL entry for this
                // page would otherwise hide the injected fault on reopen.
                let (busy, _, _): (i64, i64, i64) =
                    sqlx::query_as("PRAGMA wal_checkpoint(TRUNCATE)")
                        .fetch_one(&mut *c)
                        .await
                        .unwrap();
                assert_eq!(busy, 0);
            }
            _ => unreachable!(),
        }
        drop(c);
        store.pool().close().await;
        store.configuration_pool().close().await;
        if kind == "page" {
            let mut file = fs::OpenOptions::new().write(true).open(&path).unwrap();
            file.seek(SeekFrom::Start(page as u64)).unwrap();
            assert!(page > 0 && page as u64 + 32 <= file.metadata().unwrap().len());
            file.write_all(&[0xff; 32]).unwrap();
            file.sync_all().unwrap();
        }
        assert!(Store::connect(&url).await.is_err(), "{kind}");
        assert!(path.exists());
    }
}
#[tokio::test]
async fn recovery_uses_only_unfinished_indexes() {
    let db = Store::connect("sqlite::memory:").await.unwrap();
    for (table, predicate) in [
        ("runs", "status='running'"),
        ("llm_calls", "status='running'"),
        ("tool_rounds", "status='pending'"),
        ("tool_round_calls", "status='pending'"),
        ("storage_jobs", "status IN ('pending', 'running')"),
        ("cas_objects", "state='deleting'"),
    ] {
        let plan: (i64, i64, i64, String) = sqlx::query_as(&format!(
            "EXPLAIN QUERY PLAN SELECT rowid FROM {table} WHERE {predicate}"
        ))
        .fetch_one(db.pool())
        .await
        .unwrap();
        assert!(plan.3.contains("INDEX"), "{plan:?}");
    }
    assert!(db.recover_interrupted_runs().await.unwrap().is_empty());
    assert!(db.recover_interrupted_runs().await.unwrap().is_empty());
}
