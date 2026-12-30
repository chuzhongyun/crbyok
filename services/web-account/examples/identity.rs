//! Loopback-only login verification used by test-account-stack.sh.
use axum::http::StatusCode;
use axum::{
    extract::{Query, State},
    response::Redirect,
    routing::get,
    Router,
};
use std::collections::HashMap;
use std::{env, sync::Arc};
use tokio::{net::TcpListener, sync::Mutex};
use web_account::auth::{Pending, Provider, Subject};

struct App {
    provider: Provider,
    account_api: Option<url::Url>,
    tx: tokio::sync::mpsc::Sender<Subject>,
    pending: Mutex<Option<Pending>>,
}
async fn login(State(app): State<Arc<App>>) -> Redirect {
    let (url, pending) = app.provider.start();
    *app.pending.lock().await = Some(pending);
    Redirect::to(&url)
}
async fn callback(
    State(app): State<Arc<App>>,
    Query(mut params): Query<HashMap<String, String>>,
) -> Result<&'static str, StatusCode> {
    let invalid = StatusCode::UNAUTHORIZED;
    let pending = app.pending.lock().await.take().ok_or(invalid)?;
    let state = params.remove("state").ok_or(invalid)?;
    let outcome = app
        .provider
        .exchange(pending, &state, params.remove("code").ok_or(invalid)?)
        .await;
    match outcome {
        Ok((identity, token)) => {
            if let Some(endpoint) = &app.account_api {
                let result = reqwest::Client::new()
                    .post(endpoint.clone())
                    .bearer_auth(token.secret())
                    .send()
                    .await
                    .map_err(|_| invalid)?;
                if !result.status().is_success() {
                    eprintln!("Desktop binding refused: {}", result.status());
                    return Err(invalid);
                }
            }
            app.tx.send(identity).await.map_err(|_| invalid)?;
            Ok("verified")
        }
        Err(e) => {
            eprintln!("Login rejected: {e:?}");
            Err(invalid)
        }
    }
}

#[tokio::main]
async fn main() {
    let pool = if let Ok(path) = env::var("ACCOUNT_TEST_SOCKET") {
        let opts = sqlx::postgres::PgConnectOptions::new()
            .socket(path)
            .port(5453)
            .username("account_test")
            .database("postgres");
        Some(sqlx::PgPool::connect_with(opts).await.unwrap())
    } else {
        None
    };
    let (tx, mut rx) = tokio::sync::mpsc::channel(2);
    let issuer = env::var("TEST_ISSUER").unwrap();
    assert!(issuer.starts_with("http://127.0.0.1:") || issuer.starts_with("https://127.0.0.1:"));
    for name in ["web", "desktop"] {
        let callback_url = env::var(format!("{}_CALLBACK", name.to_uppercase())).unwrap();
        let url = url::Url::parse(&callback_url).unwrap();
        assert_eq!(url.host_str(), Some("127.0.0.1"));
        let listener = TcpListener::bind(("127.0.0.1", url.port().unwrap()))
            .await
            .unwrap();
        let provider = Provider::discover(
            issuer.clone(),
            name.into(),
            (name == "web").then(|| env::var("TEST_CLIENT_SECRET").unwrap()),
            callback_url,
        )
        .await
        .unwrap();
        let (_, pending) = provider.start();
        assert!(matches!(
            provider.finish(pending, "wrong", "invalid".into()).await,
            Err(web_account::auth::Failure::InvalidState)
        ));
        let app = Router::new()
            .route("/login", get(login))
            .route("/callback", get(callback))
            .with_state(Arc::new(App {
                provider,
                account_api: (name == "desktop" && pool.is_some()).then(|| {
                    let base = url::Url::parse(&env::var("WEB_CALLBACK").unwrap()).unwrap();
                    assert_eq!(base.host_str(), Some("127.0.0.1"));
                    base.join("/api/v1/desktop/bindings").unwrap()
                }),
                tx: tx.clone(),
                pending: Mutex::new(None),
            }));
        let app = match (&pool, name) {
            (Some(db), "web") => {
                use web_account::{
                    api::{router, Api, Config},
                    store::Store,
                };
                let config = Config {
                    origin: url.origin().ascii_serialization(),
                    issuer: issuer.clone(),
                    web_id: "web".into(),
                    desktop_id: "desktop".into(),
                    secret: env::var("TEST_CLIENT_SECRET").unwrap(),
                };
                app.merge(router(Api::new(config, Store(db.clone())).await.unwrap()))
                    .route("/", get(|| async { "account" }))
            }
            _ => app,
        };
        tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
    }
    println!("ready");
    let a = rx.recv().await.unwrap();
    let b = if let Some(db) = pool {
        let row: (String, String) =
            sqlx::query_as("SELECT issuer,subject FROM accounts WHERE issuer=$1")
                .bind(&issuer)
                .fetch_one(&db)
                .await
                .unwrap();
        Subject {
            issuer: row.0,
            subject: row.1,
            auth_time: 0,
            expires: 0,
        }
    } else {
        rx.recv().await.unwrap()
    };
    assert_eq!((&a.issuer, &a.subject), (&b.issuer, &b.subject));
    println!("matched");
    tokio::time::sleep(std::time::Duration::from_secs(90)).await;
}
