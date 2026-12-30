//! Owner-only account management. Never expose session digests, keys, or identity-provider IDs.
use crate::{
    api::Directory,
    store::{audit, lock, Session, Store},
    Error, Result,
};
use axum::{
    extract::State,
    http::{HeaderMap, StatusCode},
    routing::{get, post},
    Json, Router,
};
use serde::Deserialize;
use serde_json::Value;
use std::sync::Arc;
use uuid::Uuid;
type App = State<Arc<Directory>>;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Preferences {
    pub nickname: Option<String>,
    pub theme: Option<String>,
    pub locale: Option<String>,
}
impl Store {
    /// A separate freshly authenticated OIDC flow. Never issues a web session.
    pub async fn recover_empty(&self, sub: &crate::auth::Subject) -> Result<()> {
        let mut tx = self.0.begin().await?;
        let id:Uuid=sqlx::query_scalar("SELECT id FROM accounts WHERE issuer=$1 AND subject=$2 AND state='frozen' AND ever_trusted IS FALSE AND trust_public_key IS NULL AND trust_epoch=1 AND site.permitted(issuer,subject,$3,false) AND login_after<$3 AND $3 BETWEEN extract(epoch from now())-300 AND extract(epoch from now())+30 AND $4>extract(epoch from now()) FOR UPDATE")
        .bind(&sub.issuer).bind(&sub.subject).bind(sub.auth_time).bind(sub.expires).fetch_one(&mut *tx).await?;
        sqlx::query("UPDATE accounts SET state='active',session_epoch=session_epoch+1,login_after=$2 WHERE id=$1
        AND NOT EXISTS(SELECT 1 FROM bindings WHERE account_id=$1)
        AND NOT EXISTS(SELECT 1 FROM browsers WHERE account_id=$1)
        AND NOT EXISTS(SELECT 1 FROM browser_requests WHERE account_id=$1)
        AND NOT EXISTS(SELECT 1 FROM browser_grants WHERE account_id=$1)
        AND NOT EXISTS(SELECT 1 FROM challenges WHERE account_id=$1 AND expires_at>now())
        AND NOT EXISTS(SELECT 1 FROM web_sessions WHERE account_id=$1)
        AND NOT EXISTS(SELECT 1 FROM security_events WHERE account_id=$1 AND kind='bound') RETURNING id")
        .bind(id).bind(sub.auth_time).fetch_one(&mut *tx).await?;
        audit(&mut tx, id, "empty_recovery", None).await?;
        tx.commit().await?;
        Ok(())
    }

    pub async fn profile(&self, s: &Session) -> Result<Value> {
        Ok(sqlx::query_scalar("SELECT jsonb_build_object('nickname',nickname,'email',verified_email,'verified',verified_email IS NOT NULL,'theme',theme,'locale',locale) FROM accounts WHERE id=$1 AND state='active'").bind(s.account_id).fetch_one(&self.0).await?)
    }
    pub async fn preferences(&self, s: &Session, v: Preferences) -> Result<()> {
        if v.nickname
            .as_ref()
            .is_some_and(|n| n.chars().count() > 64 || n.chars().any(char::is_control))
            || v.theme
                .as_deref()
                .is_some_and(|t| !matches!(t, "dark" | "light"))
            || v.locale
                .as_deref()
                .is_some_and(|t| !matches!(t, "zh-CN" | "en"))
            || (v.nickname.is_none() && v.theme.is_none() && v.locale.is_none())
        {
            return Err(Error::Invalid);
        }
        let mut tx = self.0.begin().await?;
        lock(&mut tx, s, false).await?;
        sqlx::query("UPDATE accounts SET nickname=coalesce($2,nickname),theme=coalesce($3,theme),locale=coalesce($4,locale) WHERE id=$1").bind(s.account_id).bind(v.nickname.as_deref().map(str::trim)).bind(v.theme).bind(v.locale).execute(&mut *tx).await?;
        audit(&mut tx, s.account_id, "preferences", None).await?;
        tx.commit().await?;
        Ok(())
    }
    pub async fn end_sessions(&self, s: &Session, target: Option<Uuid>) -> Result<bool> {
        let mut tx = self.0.begin().await?;
        lock(&mut tx, s, true).await?;
        let removed:Vec<bool>=sqlx::query_scalar("DELETE FROM web_sessions WHERE account_id=$1 AND (public_ref=$3 OR ($3 IS NULL AND id_digest<>$2)) RETURNING id_digest=$2").bind(s.account_id).bind(&s.digest).bind(target).fetch_all(&mut *tx).await?;
        if removed.is_empty() && target.is_some() {
            return Err(Error::Missing);
        }
        audit(&mut tx, s.account_id, "session_ended", None).await?;
        tx.commit().await?;
        Ok(removed.contains(&true))
    }
    pub async fn export_personal(&self, s: &Session) -> Result<Value> {
        let mut tx = self.0.begin().await?;
        lock(&mut tx, s, true).await?;
        let data:Value=sqlx::query_scalar("SELECT jsonb_build_object('nickname',nickname,'email',verified_email,'theme',theme,'locale',locale,'events',COALESCE((SELECT jsonb_agg(jsonb_build_object('kind',kind,'time',occurred_at) ORDER BY id DESC) FROM visible_activity($1,$2,$3)),'[]'::jsonb)) FROM accounts WHERE id=$1").bind(s.account_id).bind(s.browser_id).bind(s.global).fetch_one(&mut *tx).await?;
        audit(&mut tx, s.account_id, "personal_export", None).await?;
        tx.commit().await?;
        Ok(data)
    }
}
async fn profile(State(a): App, h: HeaderMap) -> Result<Json<Value>> {
    Ok(Json(a.db.profile(&a.session(&h, false).await?).await?))
}
async fn update(State(a): App, h: HeaderMap, Json(input): Json<Preferences>) -> Result<StatusCode> {
    a.db.preferences(&a.session(&h, true).await?, input).await?;
    Ok(StatusCode::NO_CONTENT)
}
async fn others(State(a): App, h: HeaderMap) -> Result<StatusCode> {
    a.db.end_sessions(&a.session(&h, true).await?, None).await?;
    Ok(StatusCode::NO_CONTENT)
}
async fn export(
    State(a): App,
    h: HeaderMap,
) -> Result<([(&'static str, &'static str); 1], Json<Value>)> {
    let json = a.db.export_personal(&a.session(&h, true).await?).await?;
    Ok(([("cache-control", "no-store")], Json(json)))
}
pub fn router() -> Router<Arc<Directory>> {
    Router::new()
        .route("/api/v1/account/profile", get(profile).patch(update))
        .route("/api/v1/account/export", post(export))
        .route("/api/v1/sessions/revoke-others", post(others))
}
