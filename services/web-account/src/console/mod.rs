//! The console is a different process. No account routers or remote stores are mounted here.
mod auth;
mod operations;
mod users;
use crate::{auth::Provider, Error, Result};
use axum::{
    extract::{DefaultBodyLimit, Path, State},
    http::{HeaderMap, StatusCode},
    routing::{get, post},
    Json, Router,
};
use serde::Deserialize;
use serde_json::{json, Value};
use sqlx::PgPool;
use std::{env, sync::Arc};
use uuid::Uuid;
struct Console {
    pool: PgPool,
    origin: String,
    provider: Provider,
    issuer: String,
    flows: crate::login::Attempts<auth::Flow>,
}
type App = State<Arc<Console>>;
struct Actor {
    id: Uuid,
    role: String,
    version: i64,
    recent: bool,
    csrf: String,
}
impl Actor {
    fn admin(&self) -> bool {
        matches!(self.role.as_str(), "admin" | "owner")
    }
    fn strong(&self) -> Result<()> {
        if self.recent {
            Ok(())
        } else {
            Err(Error::Forbidden)
        }
    }
}
async fn me(State(app): App, h: HeaderMap) -> Result<Json<Value>> {
    let (tx, a) = app.authorize(&h, false).await?;
    tx.commit().await?;
    Ok(Json(
        json!({"id":a.id,"role":a.role,"recent":a.recent,"csrf":a.csrf}),
    ))
}
fn routes(app: Arc<Console>) -> Router {
    Router::new()
        .route("/ready", get(|| async { "ok" }))
        .route("/console/auth/prepare", post(auth::prepare))
        .route("/console/auth/login", get(auth::login))
        .route("/console/auth/callback", get(auth::callback))
        .route("/console/auth/logout", post(auth::logout))
        .route("/console/api/v1/me", get(me))
        .route("/console/api/v1/staff/invite", post(operations::invite))
        .route("/console/api/v1/users/search", post(users::search))
        .route("/console/api/v1/users/{id}/email", post(users::reveal))
        .route("/console/api/v1/staff/{id}", post(operations::staff))
        .route("/console/api/v1/cases/{id}", post(operations::case))
        .route("/console/api/v1/actions", post(operations::submit))
        .route("/console/api/v1/actions/{id}", get(operations::status))
        .route("/console/api/v1/approvals/{id}", post(operations::approve))
        .route("/console/api/v1/{view}", get(users::summary))
        .route("/console/api/v1/audit/export", post(users::export))
        .layer(DefaultBodyLimit::max(8192))
        .with_state(app)
}
pub async fn run(pool: PgPool) -> std::result::Result<(), Box<dyn std::error::Error>> {
    let addr: std::net::SocketAddr = env::var("CONSOLE_LISTEN")?.parse()?;
    if !addr.ip().is_loopback() {
        return Err("Console must listen on loopback".into());
    }
    let origin = env::var("CONSOLE_ORIGIN")?;
    let issuer = env::var("STAFF_ISSUER")?;
    let secret = env::var("CONSOLE_SECRET")?;
    if !origin.starts_with("https://")
        || url::Url::parse(&origin)?.origin().ascii_serialization() != origin
        || url::Url::parse(&issuer)?.path() != "/realms/crbyok-staff"
        || secret.len() < 32
    {
        return Err("Invalid console configuration".into());
    }
    let provider = Provider::discover(
        issuer.clone(),
        "site-console".into(),
        Some(secret),
        format!("{origin}/console/auth/callback"),
    )
    .await
    .map_err(|_| "Staff issuer unavailable")?;
    let isolated:bool=sqlx::query_scalar("SELECT current_user='remote_console' AND NOT has_table_privilege('public.accounts','SELECT') AND NOT has_table_privilege('site.members','SELECT') AND NOT has_table_privilege('site.audit','UPDATE') AND NOT has_schema_privilege('public','CREATE')").fetch_one(&pool).await?;
    if !isolated {
        return Err("Expected isolated console database role".into());
    }
    let listener = tokio::net::TcpListener::bind(addr).await?;
    axum::serve(
        listener,
        routes(Arc::new(Console {
            pool,
            origin,
            provider,
            issuer,
            flows: crate::login::Attempts::new(128),
        })),
    )
    .await?;
    Ok(())
}
