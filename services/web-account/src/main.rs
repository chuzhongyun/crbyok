mod cleanup;
use axum::{
    extract::{Request, State},
    http::{Method, StatusCode},
    middleware::{self, Next},
    response::Response,
};
use sqlx::PgPool;
use std::future::IntoFuture;
use web_account::events::{Health, Sync};

async fn readiness(
    State(health): State<Health>,
    mut req: Request,
    next: Next,
) -> Result<Response, StatusCode> {
    let path = req.uri().path();
    if !health.ready()
        && req.method() != Method::DELETE
        && !matches!(
            path,
            "/api/v1/me"
                | "/auth/logout"
                | "/api/v1/sessions/revoke-all"
                | "/api/v1/sessions/revoke-others"
                | "/live"
        )
    {
        return Err(StatusCode::SERVICE_UNAVAILABLE);
    }
    req.extensions_mut().insert(health);
    Ok(next.run(req).await)
}
use std::{env, net::SocketAddr};
use web_account::{
    api::{router, Api, Config},
    store::Store,
};

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    let pool = PgPool::connect(&env::var("DATABASE_URL")?).await?;
    if env::args().nth(1).as_deref() == Some("site-console") {
        return web_account::console::run(pool).await;
    }
    if env::args().nth(1).as_deref() == Some("cleanup-identities") {
        return cleanup::run(pool, env::args().nth(2).as_deref() == Some("--once"))
            .await
            .map_err(Into::into);
    }
    if env::args().nth(1).as_deref() == Some("sync-identity-once") {
        Sync::configure(Store(pool))?.once().await?;
        return Ok(());
    }
    let db = Store::migrate(pool)
        .await
        .map_err(|_| "Account database unavailable")?;
    if env::args().nth(1).as_deref() == Some("migrate") {
        return Ok(());
    }
    if env::args().nth(1).as_deref() == Some("freeze-restored") {
        return db
            .invalidate_restored_database()
            .await
            .map_err(|_| "Restore freeze failed".into());
    }
    // A single account process owns presence. Persisted last_seen is never
    // authority to resurrect a listener after a process restart.
    let mut tx = db.0.begin().await?;
    sqlx::query(
        "UPDATE bindings SET last_seen=NULL,generation=generation+1 WHERE last_seen IS NOT NULL",
    )
    .execute(&mut *tx)
    .await?;
    sqlx::query("DELETE FROM connections")
        .execute(&mut *tx)
        .await?;
    tx.commit().await?;
    let address: SocketAddr = env::var("ACCOUNT_LISTEN")?.parse()?;
    if !address.ip().is_loopback() {
        return Err("Listen on loopback behind the TLS proxy".into());
    }
    let config = Config {
        origin: env::var("WEB_ORIGIN")?,
        issuer: env::var("OIDC_ISSUER")?,
        web_id: env::var("OIDC_WEB_ID")?,
        desktop_id: env::var("OIDC_DESKTOP_ID")?,
        secret: env::var("OIDC_WEB_SECRET")?,
    };
    let sync = Sync::configure(db.clone())?;
    let (tx, health) = Health::channel();
    let app = router(
        Api::new(config, db.clone())
            .await
            .map_err(|_| "Identity provider unavailable")?,
    );
    let app = app
        .merge(
            web_account::tickets::internal(db.clone(), &env::var("RELAY_SECRET")?)
                .map_err(|_| "invalid relay key")?,
        )
        .merge(web_account::presence::router(db.clone()))
        .route("/live", axum::routing::get(|| async { "ok" }))
        .route("/ready", axum::routing::get(|| async { "ok" }))
        .layer(middleware::from_fn_with_state(health, readiness));
    let listener = tokio::net::TcpListener::bind(address).await?;
    let app_db = db.clone();
    tokio::spawn(async move {
        let mut timer = tokio::time::interval(std::time::Duration::from_secs(60));
        loop {
            timer.tick().await;
            if db.cleanup().await.is_err() {
                eprintln!("Account cleanup failed");
            }
        }
    });
    let mut policies = tokio::spawn(app_db.site_worker());
    let mut worker = tokio::spawn(sync.run(tx));
    tokio::select! {
        _=&mut policies=>return Err("Site policy worker unexpectedly stopped".into()),
        _=&mut worker=>return Err("Identity worker unexpectedly stopped".into()),
        result=axum::serve(listener,app).into_future()=>result?,
    }
    worker.abort();
    Ok(())
}
