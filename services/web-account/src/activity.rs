//! A cursor is a public event reference, never the global database sequence.
use crate::{
    api::Directory,
    store::{lock, Session, Store},
    Error, Result,
};
use axum::{
    extract::{Path, Query, State},
    http::{HeaderMap, StatusCode},
    routing::{get, post},
    Json, Router,
};
use serde::Deserialize;
use serde_json::Value;
use std::sync::Arc;
use uuid::Uuid;
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Filter {
    pub before: Option<Uuid>,
    pub kind: Option<String>,
}
impl Store {
    pub async fn activity(&self, s: &Session, filter: Filter) -> Result<Vec<Value>> {
        if filter.kind.as_ref().is_some_and(|k| {
            k.is_empty() || k.len() > 32 || !k.bytes().all(|b| b.is_ascii_lowercase() || b == b'_')
        }) {
            return Err(Error::Invalid);
        }
        let mut tx = self.0.begin().await?;
        lock(&mut tx, s, false).await?;
        let rows=sqlx::query_scalar("WITH items AS (SELECT * FROM visible_activity($1,$2,$3) WHERE ($4::text IS NULL OR kind=$4))
     SELECT jsonb_build_object('id',public_ref,'kind',kind,'time',occurred_at,'read',read_at IS NOT NULL)
     FROM items WHERE $5::uuid IS NULL OR id<(SELECT id FROM items WHERE public_ref=$5) ORDER BY id DESC LIMIT 13")
    .bind(s.account_id).bind(s.browser_id).bind(s.global).bind(filter.kind).bind(filter.before).fetch_all(&mut *tx).await?;
        tx.commit().await?;
        Ok(rows)
    }
    pub async fn mark_read(&self, s: &Session, id: Uuid) -> Result<()> {
        let mut tx = self.0.begin().await?;
        lock(&mut tx, s, false).await?;
        sqlx::query("UPDATE security_events e SET read_at=coalesce(read_at,now()) WHERE public_ref=$4
     AND EXISTS(SELECT FROM visible_activity($1,$2,$3) v WHERE v.public_ref=e.public_ref) RETURNING id")
    .bind(s.account_id).bind(s.browser_id).bind(s.global).bind(id).fetch_one(&mut *tx).await?;
        tx.commit().await?;
        Ok(())
    }
}
async fn list(
    State(api): State<Arc<Directory>>,
    h: HeaderMap,
    Query(query): Query<Filter>,
) -> Result<Json<Vec<Value>>> {
    Ok(Json(
        api.db
            .activity(&api.session(&h, false).await?, query)
            .await?,
    ))
}
async fn read(
    State(api): State<Arc<Directory>>,
    h: HeaderMap,
    Path(id): Path<Uuid>,
) -> Result<StatusCode> {
    api.db.mark_read(&api.session(&h, true).await?, id).await?;
    Ok(StatusCode::NO_CONTENT)
}
pub fn router() -> Router<Arc<Directory>> {
    Router::new()
        .route("/api/v1/security-events", get(list))
        .route("/api/v1/security-events/{id}/read", post(read))
}
