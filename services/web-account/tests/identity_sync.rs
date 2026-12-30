use axum::{
    extract::Query,
    http::StatusCode,
    routing::{get, post},
    Json, Router,
};
use serde_json::{json, Value};
use sqlx::{postgres::PgConnectOptions, PgPool};
use std::{
    collections::HashMap,
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc,
    },
    time::{Duration, Instant},
};
use web_account::{
    events::{Health, Sync},
    store::Store,
};

#[test]
fn freshness_is_bounded_by_completed_cycle_and_worker_lifetime() {
    let (tx, state) = Health::channel();
    assert!(!state.ready());
    tx.send_replace(Some(Instant::now() - Duration::from_secs(31)));
    assert!(!state.ready());
    tx.send_replace(Some(Instant::now()));
    assert!(state.ready());
    drop(tx);
    assert!(!state.ready());
}

#[tokio::test]
async fn interrupted_page_and_replay() {
    let dir = std::env::var("ACCOUNT_TEST_SOCKET").unwrap();
    let pool = PgPool::connect_with(
        PgConnectOptions::new()
            .socket(&dir)
            .port(5453)
            .username("account_test")
            .database("postgres"),
    )
    .await
    .unwrap();
    let db = Store::migrate(pool).await.unwrap();
    let sock = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let origin = format!("http://{}", sock.local_addr().unwrap());
    let issuer = format!("{origin}/realms/test");
    let time = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_millis() as i64;
    let before = (time - 2000).to_string();
    let file = std::path::Path::new(&dir).join("sync-checkpoint");
    std::env::set_var("EVENT_CURSOR", &file);
    std::env::set_var("OIDC_ISSUER", &issuer);
    std::env::set_var("EVENT_CLIENT_SECRET", "fixture");
    std::env::set_var("KEYCLOAK_PRIVATE_ORIGIN", &origin);
    let interrupted = Arc::new(AtomicBool::new(true));
    let flag = interrupted.clone();
    let app=Router::new().route("/realms/test/protocol/openid-connect/token",post(||async{Json(json!({"access_token":"fixture","expires_in":60}))}))
    .route("/admin/realms/test/admin-events",get(||async{Json(json!([]))}))
    .route("/admin/realms/test/events",get(move |Query(q):Query<HashMap<String,String>>|{
        let flag=flag.clone();
        async move{
            assert_eq!(q["max"],"100");
            let event=json!({"time":time,"type":"UPDATE_PASSWORD","userId":"test"});
            if q["first"]=="0" {return Ok(Json(Value::Array(vec![event;100])))}
            assert_eq!(q["first"],"100");
            if flag.swap(false,Ordering::SeqCst){return Err(StatusCode::SERVICE_UNAVAILABLE)}
            Ok(Json(json!([{"time":time,"type":"UPDATE_PASSWORD","error":"failure","userId":"other"},event])))
        }
    }));
    let task = tokio::spawn(async move { axum::serve(sock, app).await.unwrap() });
    sqlx::query("INSERT INTO accounts(id,issuer,subject,created_at) VALUES($1,$2,'test',now()-interval '60 seconds')").bind(uuid::Uuid::new_v4()).bind(&issuer).execute(&db.0).await.unwrap();
    let mut worker = Sync::configure(db.clone()).unwrap();
    assert!(worker.once().await.is_err());
    std::fs::write(&file, &before).unwrap();
    assert!(worker.once().await.is_err());
    assert_eq!(std::fs::read_to_string(&file).unwrap(), before);
    assert_eq!(worker.once().await, Ok(101));
    assert_ne!(std::fs::read_to_string(&file).unwrap(), before);
    let row: (String, i64) =
        sqlx::query_as("SELECT state,session_epoch FROM accounts WHERE issuer=$1")
            .bind(&issuer)
            .fetch_one(&db.0)
            .await
            .unwrap();
    assert_eq!(row, ("frozen".into(), 2));
    task.abort();
}
