//! A blocked identity can ask for review without receiving a user session.
use crate::{
    api::{cookie, set_cookie, Api},
    auth::Subject,
    digest, random, Error, Result,
};
use axum::{
    extract::State,
    http::{header, HeaderMap, StatusCode},
    response::{IntoResponse, Redirect, Response},
    Json,
};
use serde::Deserialize;
use serde_json::{json, Value};
use std::sync::Arc;
use uuid::Uuid;
const CASE: &str = "__Host-crbyok_case";
pub(crate) async fn restricted(app: &Api, sub: &Subject) -> Result<Option<Response>> {
    let key = hex::encode(random()?);
    let inserted=sqlx::query("INSERT INTO site.case_sessions(digest,member)
 SELECT $1,ref FROM site.members WHERE issuer=$2 AND subject=$3 AND missing_since IS NULL AND banned_until>now()")
 .bind(digest(key.as_bytes())).bind(&sub.issuer).bind(&sub.subject).execute(&app.db.0).await?;
    if inserted.rows_affected() == 0 {
        return Ok(None);
    }
    let mut r = Redirect::to("/account/review").into_response();
    set_cookie(&mut r, CASE, &key, Some(300))?;
    Ok(Some(r))
}
fn csrf(key: &str) -> String {
    hex::encode(digest(format!("review/v1/{key}").as_bytes()))
}
pub(crate) async fn details(State(app): State<Arc<Api>>, h: HeaderMap) -> Result<Json<Value>> {
    let key = cookie(&h, CASE)?;
    let v:Value=sqlx::query_scalar("SELECT jsonb_build_object('reason',m.reason,'until',CASE WHEN isfinite(m.banned_until) THEN m.banned_until END,
 'cases',coalesce((SELECT jsonb_agg(jsonb_build_object('reason',reason,'decision',decision)) FROM (SELECT reason,decision FROM site.cases WHERE member=m.ref ORDER BY created DESC LIMIT 10) t),'[]'::jsonb))
 FROM site.case_sessions c JOIN site.members m ON m.ref=c.member WHERE c.digest=$1 AND c.expires>now() AND m.banned_until>now() AND m.missing_since IS NULL").bind(digest(key.as_bytes())).fetch_optional(&app.db.0).await?.ok_or(Error::Unauthorized)?;
    Ok(Json(json!({"csrf":csrf(key),"review":v})))
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Input {
    reason: String,
}
pub(crate) async fn submit(
    State(app): State<Arc<Api>>,
    h: HeaderMap,
    Json(input): Json<Input>,
) -> Result<StatusCode> {
    let key = cookie(&h, CASE)?;
    if h.get(header::ORIGIN).and_then(|v| v.to_str().ok()) != Some(app.config.origin.as_str())
        || h.get("x-csrf-token").and_then(|v| v.to_str().ok()) != Some(&csrf(key))
    {
        return Err(Error::Forbidden);
    }
    if !matches!(input.reason.as_str(), "appeal" | "privacy" | "security") {
        return Err(Error::Invalid);
    }
    let mut tx = app.db.0.begin().await?;
    let member:Uuid=sqlx::query_scalar("SELECT m.ref FROM site.case_sessions c JOIN site.members m ON m.ref=c.member WHERE c.digest=$1 AND c.expires>now() AND m.banned_until>now() AND m.missing_since IS NULL FOR UPDATE OF m").bind(digest(key.as_bytes())).fetch_optional(&mut *tx).await?.ok_or(Error::Unauthorized)?;
    let result=sqlx::query("INSERT INTO site.cases(member,reason) SELECT $1,$2 WHERE NOT EXISTS(SELECT FROM site.cases WHERE member=$1 AND reason=$2 AND created>now()-interval '1 day') ON CONFLICT DO NOTHING").bind(member).bind(input.reason).execute(&mut *tx).await?;
    if result.rows_affected() == 0 {
        return Err(Error::Conflict);
    }
    tx.commit().await?;
    Ok(StatusCode::NO_CONTENT)
}
pub(crate) async fn public_status(State(app): State<Arc<Api>>) -> Result<Json<Value>> {
    Ok(Json(sqlx::query_scalar("SELECT jsonb_build_object('announcement',announcement,'stopped',stopped,'maintenance',maintenance,'accepting',admission_until IS NULL) FROM site.settings").fetch_one(&app.db.0).await?))
}
