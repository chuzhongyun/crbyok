use crate::{
    auth::{Pending, Provider, Subject},
    digest, random,
    revocation::Revoke,
    store::{Challenge, Enrollment, Machine, Session, Store},
    Error, Result,
};
use axum::{
    extract::{DefaultBodyLimit, OriginalUri, Path, Query, State},
    http::{header, HeaderMap, HeaderValue, StatusCode},
    response::{IntoResponse, Redirect, Response},
    routing::{delete, get, post},
    Json, Router,
};
use serde::Deserialize;
use serde_json::{json, Value};
use std::{
    sync::Arc,
    time::{Duration, SystemTime, UNIX_EPOCH},
};
use uuid::Uuid;

const COOKIE: &str = "__Host-crbyok_session";
const FLOW: &str = "__Host-crbyok_login";

pub struct Config {
    pub origin: String,
    pub issuer: String,
    pub web_id: String,
    pub secret: String,
    pub desktop_id: String,
}
pub struct Api {
    pub(crate) config: Config,
    provider: Provider,
    http: reqwest::Client,
    pub(crate) db: Store,
    flows: Arc<crate::login::Attempts<Flow>>,
}
type App = State<Arc<Api>>;

fn csrf(token: &str) -> String {
    hex::encode(digest(format!("crbyok-web-csrf-v1/{token}").as_bytes()))
}
pub(crate) fn cookie<'a>(h: &'a HeaderMap, name: &str) -> Result<&'a str> {
    let mut values = h
        .get_all(header::COOKIE)
        .iter()
        .filter_map(|v| v.to_str().ok())
        .flat_map(|line| line.split(';'))
        .filter_map(|part| part.trim().split_once('='))
        .filter_map(|(key, v)| (key == name).then_some(v));
    let v = values.next().ok_or(Error::Unauthorized)?;
    if values.next().is_some() || v.len() != 64 || !v.bytes().all(|c| c.is_ascii_hexdigit()) {
        return Err(Error::Unauthorized);
    }
    Ok(v)
}
pub(crate) fn set_cookie(
    response: &mut Response,
    name: &str,
    value: &str,
    lifetime: Option<u64>,
) -> Result<()> {
    let age = lifetime
        .map(|n| format!("; Max-Age={n}"))
        .unwrap_or_default();
    let line = format!("{name}={value}; Path=/; HttpOnly; Secure; SameSite=Lax{age}");
    response.headers_mut().append(
        header::SET_COOKIE,
        HeaderValue::from_str(&line).map_err(|_| Error::Invalid)?,
    );
    Ok(())
}

impl Api {
    pub async fn new(config: Config, db: Store) -> Result<Arc<Self>> {
        let origin = url::Url::parse(&config.origin).map_err(|_| Error::Invalid)?;
        if origin.origin().ascii_serialization() != config.origin
            || config.secret.is_empty()
            || config.web_id == config.desktop_id
        {
            return Err(Error::Invalid);
        }
        let provider = Provider::discover(
            config.issuer.clone(),
            config.web_id.clone(),
            Some(config.secret.clone()),
            format!("{}/auth/callback", config.origin),
        )
        .await
        .map_err(|_| Error::Unavailable)?;
        let http = web_identity::http_builder()
            .timeout(Duration::from_secs(8))
            .redirect(reqwest::redirect::Policy::none())
            .build()
            .map_err(|_| Error::Unavailable)?;
        Ok(Arc::new(Self {
            config,
            provider,
            http,
            db,
            flows: Arc::new(crate::login::Attempts::new(1024)),
        }))
    }
    async fn desktop(&self, h: &HeaderMap) -> Result<Subject> {
        let token = h
            .get(header::AUTHORIZATION)
            .and_then(|s| s.to_str().ok())
            .and_then(|s| s.strip_prefix("Bearer "))
            .filter(|v| !v.is_empty())
            .ok_or(Error::Unauthorized)?;
        let claims: DesktopClaims = self
            .provider
            .access_claims(token)
            .ok_or(Error::Unauthorized)?;
        let subject = claims.validate(&self.config)?;
        let response = self
            .http
            .post(format!(
                "{}/protocol/openid-connect/token/introspect",
                self.config.issuer
            ))
            .basic_auth(&self.config.web_id, Some(&self.config.secret))
            .form(&[("token", token)])
            .send()
            .await
            .and_then(|r| r.error_for_status())
            .map_err(|_| Error::Unavailable)?;
        let state: Value = response.json().await.map_err(|_| Error::Unauthorized)?;
        if state["active"] != true
            || state["sub"] != subject.subject
            || state["client_id"] != self.config.desktop_id
        {
            return Err(Error::Unauthorized);
        }
        Ok(subject)
    }
}

#[derive(Deserialize)]
struct DesktopClaims {
    iss: String,
    sub: String,
    exp: i64,
    auth_time: i64,
    azp: String,
    aud: Value,
    amr: Vec<String>,
    email_verified: bool,
    typ: String,
}
impl DesktopClaims {
    fn validate(self, c: &Config) -> Result<Subject> {
        let now = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_err(|_| Error::Unavailable)?
            .as_secs() as i64;
        let audience = self.aud == c.web_id
            || self
                .aud
                .as_array()
                .is_some_and(|arr| arr.iter().any(|s| s == &c.web_id));
        if self.iss != c.issuer
            || self.azp != c.desktop_id
            || self.typ != "Bearer"
            || !audience
            || self.exp <= now
            || !self.email_verified
            || self.sub.is_empty()
            || !(now - 300..=now + 30).contains(&self.auth_time)
            || !["otp", "pwd"]
                .iter()
                .all(|v| self.amr.iter().any(|m| m == v))
        {
            return Err(Error::Forbidden);
        }
        Ok(Subject {
            issuer: self.iss,
            subject: self.sub,
            auth_time: self.auth_time,
            expires: self.exp,
        })
    }
}

#[path = "user_login.rs"]
mod user_login;
use user_login::{callback, identity_action, login, prepare, Flow};
pub struct Directory {
    flows: Arc<crate::login::Attempts<Flow>>,
    issuer: String,
    origin: String,
    pub(crate) db: Store,
}
type Browser = State<Arc<Directory>>;
impl Directory {
    pub(crate) async fn session(&self, h: &HeaderMap, write: bool) -> Result<Session> {
        let token = cookie(h, COOKIE)?;
        if write
            && (h.get(header::ORIGIN).and_then(|v| v.to_str().ok()) != Some(&self.origin)
                || h.get("x-csrf-token").and_then(|v| v.to_str().ok()) != Some(&csrf(token)))
        {
            return Err(Error::Forbidden);
        }
        self.db.session(token).await
    }
}
async fn list(State(api): Browser, h: HeaderMap, Path(kind): Path<String>) -> Result<Json<Value>> {
    let s = api.session(&h, false).await?;
    if kind == "me" {
        return Ok(Json(
            json!({"issuer":api.issuer,"account_id":s.account_id,"browser_id":s.browser_id,"scope":s.browser_id.map(|_|if s.global{"account"}else{"per_binding"}),"root":s.root,"epoch":s.epoch,"recent":s.recent,"csrf":csrf(cookie(&h,COOKIE)?)}),
        ));
    }
    Ok(Json(Value::Array(api.db.list(&s, &kind).await?)))
}
async fn challenge(State(api): Browser, h: HeaderMap) -> Result<Json<Challenge>> {
    Ok(Json(api.db.challenge(&api.session(&h, true).await?).await?))
}
#[derive(Deserialize)]
struct Resume {
    browser_id: Uuid,
    challenge: Uuid,
    response: Vec<u8>,
}
async fn resume(State(api): Browser, h: HeaderMap, Json(input): Json<Resume>) -> Result<Response> {
    let s = api.session(&h, true).await?;
    let token = api
        .db
        .resume(&s, input.browser_id, input.challenge, &input.response)
        .await?;
    let mut r = StatusCode::NO_CONTENT.into_response();
    set_cookie(&mut r, COOKIE, &token, s.remembered.then_some(30 * 86400))?;
    Ok(r)
}
async fn register(
    State(api): Browser,
    h: HeaderMap,
    Json(input): Json<Enrollment>,
) -> Result<Response> {
    let session = api.session(&h, true).await?;
    let token = api.db.register(&session, &input).await?;
    renew(&token, session.remembered)
}
pub(crate) fn renew(token: &str, remembered: bool) -> Result<Response> {
    let mut r = StatusCode::NO_CONTENT.into_response();
    set_cookie(&mut r, COOKIE, token, remembered.then_some(30 * 86400))?;
    Ok(r)
}
async fn close(api: &Directory, h: HeaderMap, action: Revoke) -> Result<Response> {
    let session = api.session(&h, true).await?;
    let _gate = if let Ok(key) = cookie(&h, FLOW) {
        api.flows.invalidate(key).await
    } else {
        None
    };
    api.db.revoke(&session, action).await?;
    // Revocation is authoritative in the database. A late Set-Cookie deletion
    // could erase a newer login from another tab. The next login replaces it.
    Ok(StatusCode::NO_CONTENT.into_response())
}
async fn logout(State(api): Browser, h: HeaderMap) -> Result<Response> {
    close(&api, h, Revoke::Logout).await
}
async fn all(State(api): Browser, h: HeaderMap) -> Result<Response> {
    close(&api, h, Revoke::Sessions).await
}
async fn remove(State(api): Browser, h: HeaderMap) -> Result<Response> {
    close(&api, h, Revoke::Delete).await
}
async fn revoke(
    State(api): Browser,
    h: HeaderMap,
    Path((kind, id)): Path<(String, Uuid)>,
) -> Result<Response> {
    if kind == "sessions" {
        let s = api.session(&h, true).await?;
        api.db.end_sessions(&s, Some(id)).await?;
        return Ok(StatusCode::NO_CONTENT.into_response());
    }
    let op = match kind.as_str() {
        "computers" => Revoke::Computer(id),
        "browsers" => Revoke::Browser(id),
        _ => return Err(Error::Missing),
    };
    api.db.revoke(&api.session(&h, true).await?, op).await?;
    Ok(StatusCode::NO_CONTENT.into_response())
}
async fn pending(State(api): App, h: HeaderMap) -> Result<Json<Challenge>> {
    Ok(Json(api.db.pending(&api.desktop(&h).await?).await?))
}
async fn confirm(
    State(api): App,
    h: HeaderMap,
    Path(id): Path<Uuid>,
    Json(machine): Json<Machine>,
) -> Result<StatusCode> {
    if id != machine.device.id {
        return Err(Error::Invalid);
    }
    api.db.confirm(&api.desktop(&h).await?, &machine).await?;
    Ok(StatusCode::NO_CONTENT)
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct TrustReset {
    binding_id: Uuid,
    credential: [u8; 32],
}
async fn reset(State(api): App, h: HeaderMap, Json(input): Json<TrustReset>) -> Result<StatusCode> {
    api.db
        .reset_trust(&api.desktop(&h).await?, input.binding_id, &input.credential)
        .await?;
    Ok(StatusCode::NO_CONTENT)
}
#[derive(Deserialize)]
struct Rotation {
    id: Uuid,
    old: [u8; 32],
    new: [u8; 32],
}
async fn rotate(State(api): App, Json(r): Json<Rotation>) -> Result<StatusCode> {
    api.db.rotate(r.id, &r.old, &r.new).await?;
    Ok(StatusCode::NO_CONTENT)
}
async fn unlink(
    State(api): App,
    Path(id): Path<Uuid>,
    Json(revoke): Json<[u8; 32]>,
) -> Result<StatusCode> {
    api.db.unlink(id, &revoke).await?;
    Ok(StatusCode::NO_CONTENT)
}
pub fn directory(origin: String, issuer: String, db: Store) -> Router {
    directory_with_flows(
        origin,
        issuer,
        db,
        Arc::new(crate::login::Attempts::new(1024)),
    )
}
fn directory_with_flows(
    origin: String,
    issuer: String,
    db: Store,
    flows: Arc<crate::login::Attempts<Flow>>,
) -> Router {
    Router::new()
        .merge(crate::tickets::browser())
        .merge(crate::enrollment::router())
        .merge(crate::account_center::router())
        .merge(crate::activity::router())
        .route("/auth/logout", post(logout))
        .route("/api/v1/{kind}", get(list))
        .route("/api/v1/{kind}/{id}", delete(revoke))
        .route("/api/v1/sessions/revoke-all", post(all))
        .route("/api/v1/account", delete(remove))
        .route("/api/v1/browsers/challenge", post(challenge))
        .route("/api/v1/browsers/resume", post(resume))
        .route("/api/v1/browsers/register", post(register))
        .layer(DefaultBodyLimit::max(8192))
        .with_state(Arc::new(Directory {
            origin,
            issuer,
            db,
            flows,
        }))
}
pub fn router(api: Arc<Api>) -> Router {
    let sessions = directory_with_flows(
        api.config.origin.clone(),
        api.config.issuer.clone(),
        api.db.clone(),
        api.flows.clone(),
    );
    Router::new()
        .route(
            "/api/v1/site/status",
            get(crate::site::cases::public_status),
        )
        .route(
            "/api/v1/site/review",
            get(crate::site::cases::details).post(crate::site::cases::submit),
        )
        .route("/auth/prepare", post(prepare))
        .route("/auth/login", get(login))
        .route("/auth/restore", get(login))
        .route("/api/v1/account/identity-actions", post(identity_action))
        .route("/auth/register", get(login))
        .route("/auth/recover", get(login))
        .route("/auth/callback", get(callback))
        .route("/api/v1/desktop/bindings", post(pending))
        .route("/api/v1/desktop/bindings/{id}/confirm", post(confirm))
        .route("/api/v1/desktop/trust/reset", post(reset))
        .route("/api/v1/desktop/credentials/rotate", post(rotate))
        .route("/api/v1/desktop/bindings/{id}", delete(unlink))
        .layer(DefaultBodyLimit::max(8192))
        .with_state(api)
        .merge(sessions)
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn duplicate_session_is_denied() {
        let mut h = HeaderMap::new();
        let v = HeaderValue::from_str(&format!("{COOKIE}={}", "f".repeat(64))).unwrap();
        h.append(header::COOKIE, v.clone());
        assert!(cookie(&h, COOKIE).is_ok());
        h.append(header::COOKIE, v);
        assert!(cookie(&h, COOKIE).is_err());
    }

    #[test]
    fn desktop_requires_fresh_mfa_and_resource_audience() {
        let config = Config {
            origin: "https://web.invalid".into(),
            issuer: "https://accounts.invalid".into(),
            web_id: "site".into(),
            desktop_id: "computer".into(),
            secret: "fixture".into(),
        };
        let now = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_secs() as i64;
        let claims = || DesktopClaims {
            iss: config.issuer.clone(),
            sub: "user".into(),
            exp: now + 120,
            auth_time: now,
            azp: config.desktop_id.clone(),
            aud: json!(["site"]),
            amr: vec!["otp".into(), "pwd".into()],
            email_verified: true,
            typ: "Bearer".into(),
        };
        assert!(claims().validate(&config).is_ok());
        for c in [
            DesktopClaims {
                aud: json!("another"),
                ..claims()
            },
            DesktopClaims {
                azp: "site".into(),
                ..claims()
            },
            DesktopClaims {
                typ: "ID".into(),
                ..claims()
            },
            DesktopClaims {
                email_verified: false,
                ..claims()
            },
            DesktopClaims {
                amr: vec!["pwd".into()],
                ..claims()
            },
            DesktopClaims {
                auth_time: now - 301,
                ..claims()
            },
            DesktopClaims {
                exp: now,
                ..claims()
            },
        ] {
            assert!(c.validate(&config).is_err())
        }
    }
}
