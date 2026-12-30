use super::*;
use crate::login::{self, retry, Callback, QueryResult};
use crate::{
    api::{cookie, set_cookie},
    auth::{Failure, Pending, Subject},
    digest, random,
};
use axum::{
    http::header,
    response::{IntoResponse, Redirect, Response},
};

const COOKIE: &str = "__Host-crbyok_console";
const FLOW: &str = "__Host-crbyok_console_login";
pub(super) struct Flow {
    pending: Pending,
    original: Option<(Uuid, Vec<u8>)>,
}
pub(super) async fn prepare(State(app): App, h: HeaderMap) -> Result<Response> {
    login::prepare(&app.flows, &h, &app.origin, FLOW)
}
pub(super) fn csrf(token: &str) -> String {
    hex::encode(digest(format!("site-console/v1/{token}").as_bytes()))
}
pub(super) async fn login(State(app): App, h: HeaderMap) -> Result<Response> {
    let original = if cookie(&h, COOKIE).is_ok() {
        match app.authorize(&h, false).await {
            Ok((_, actor)) => Some((actor.id, digest(cookie(&h, COOKIE)?.as_bytes()))),
            Err(Error::Unauthorized) => None,
            Err(e) => return Err(e),
        }
    } else {
        None
    };
    let Ok(key) = cookie(&h, FLOW) else {
        return Ok(retry("/console/#start:/console/auth/login"));
    };
    let (url, pending) = app.provider.start();
    if let Err(e) = app.flows.start(key, &url, Flow { pending, original }) {
        return match e {
            Error::Limit => Ok(retry("/console/#login-limit")),
            e => Err(e),
        };
    }
    Ok(Redirect::to(&url).into_response())
}
pub(super) async fn callback(
    State(app): App,
    h: HeaderMap,
    query: QueryResult,
) -> Result<Response> {
    const EXPIRED: &str = "/console/#login-expired";
    let (Ok(key), Some(cb)) = (cookie(&h, FLOW), Callback::parse(query, &app.issuer)) else {
        return Ok(retry(EXPIRED));
    };
    let Some((flow, gate)) = app.flows.take(key, &cb.state) else {
        return Ok(retry(EXPIRED));
    };
    let Some(code) = cb.code else {
        return Ok(retry(EXPIRED));
    };
    let (subject, email) = match app.provider.finish_web(flow.pending, &cb.state, code).await {
        Ok(identity) => identity,
        Err(Failure::StrongLoginRequired) => return Ok(retry("/console/#verify-again")),
        Err(Failure::InvalidState) => return Ok(retry(EXPIRED)),
        Err(_) => return Ok(retry("/console/#login-failed")),
    };
    let mut commit = gate.lock().await;
    if commit.closed {
        return Ok(retry(EXPIRED));
    }
    let identity = digest(subject.subject.as_bytes());
    let generation = flow.original.as_ref().map(|(_, digest)| digest.clone());
    if let Some(winner) = commit.winners.get(&generation) {
        return Ok(retry(if *winner == identity {
            "/console/#login-complete"
        } else {
            "/console/#login-conflict"
        }));
    }
    if flow.original.is_none() && cookie(&h, COOKIE).is_ok() {
        match app.authorize(&h, false).await {
            Ok(_) => return Ok(retry("/console/#login-conflict")),
            Err(Error::Unauthorized) => (),
            Err(e) => return Err(e),
        }
    }
    match establish(&app, &h, flow.original, subject, email).await {
        Ok(r) => {
            commit.winners.insert(generation, identity);
            Ok(r)
        }
        Err(Error::Forbidden | Error::Unauthorized) => Ok(retry("/console/#staff-unavailable")),
        Err(_) => Ok(retry("/console/#login-failed")),
    }
}

async fn establish(
    app: &Console,
    h: &HeaderMap,
    original: Option<(Uuid, Vec<u8>)>,
    subject: Subject,
    email: String,
) -> Result<Response> {
    let mut tx = app.pool.begin().await?;
    if original.is_none() {
        sqlx::query("SELECT site.activate($1,$2,$3,$4)")
            .bind(&subject.issuer)
            .bind(&subject.subject)
            .bind(email)
            .bind(subject.auth_time)
            .execute(&mut *tx)
            .await?;
    }
    let (id,version,role):(Uuid,i64,String)=sqlx::query_as("SELECT ref,version,role FROM site.staff WHERE issuer=$1 AND subject=$2 AND enabled AND login_after<$3 AND (SELECT ready FROM site.staff_health)")
  .bind(subject.issuer).bind(subject.subject).bind(subject.auth_time).fetch_optional(&mut *tx).await?.ok_or(Error::Forbidden)?;
    if let Some((original, prior)) = original {
        if original != id || prior != digest(cookie(h, COOKIE)?.as_bytes()) {
            return Err(Error::Forbidden);
        }
        sqlx::query(
            "DELETE FROM site.sessions WHERE digest=$1 AND staff=$2 AND version=$3 RETURNING staff",
        )
        .bind(digest(cookie(h, COOKIE)?.as_bytes()))
        .bind(id)
        .bind(version)
        .fetch_one(&mut *tx)
        .await?;
    }
    let token = hex::encode(random()?);
    sqlx::query("INSERT INTO site.sessions(digest,staff,version,auth_time,idle_until) VALUES($1,$2,$3,$4,now()+interval '15 minutes')")
  .bind(digest(token.as_bytes())).bind(id).bind(version).bind(subject.auth_time).execute(&mut *tx).await?;
    sqlx::query(
        "INSERT INTO site.audit(actor,role,action,result) VALUES($1,$2,'login','authenticated')",
    )
    .bind(id)
    .bind(role)
    .execute(&mut *tx)
    .await?;
    tx.commit().await?;
    let mut response = Redirect::to("/console/").into_response();
    set_cookie(&mut response, COOKIE, &token, None)?;

    Ok(response)
}
impl Console {
    pub(super) async fn authorize(
        &self,
        h: &HeaderMap,
        write: bool,
    ) -> Result<(crate::store::Tx<'static>, Actor)> {
        let token = cookie(h, COOKIE)?;
        let csrf = csrf(token);
        if write
            && (h.get(header::ORIGIN).and_then(|s| s.to_str().ok()) != Some(&self.origin)
                || h.get("x-csrf-token").and_then(|s| s.to_str().ok()) != Some(&csrf))
        {
            return Err(Error::Forbidden);
        }
        let mut tx = self.pool.begin().await?;
        let (id,version,role,recent):(Uuid,i64,Option<String>,bool)=sqlx::query_as("UPDATE site.sessions SET idle_until=now()+interval '15 minutes' WHERE digest=$1 AND idle_until>now() AND expires_at>now() AND (SELECT ready FROM site.staff_health) RETURNING staff,version,site.active_role(staff,version,auth_time),auth_time>=extract(epoch from now())-300")
    .bind(digest(token.as_bytes())).fetch_optional(&mut *tx).await?.ok_or(Error::Unauthorized)?;
        Ok((
            tx,
            Actor {
                id,
                version,
                role: role.ok_or(Error::Unauthorized)?,
                recent,
                csrf,
            },
        ))
    }
}
pub(super) async fn logout(State(app): App, h: HeaderMap) -> Result<Response> {
    // Never hold a database row while waiting for a callback's commit gate.
    let (check, _) = app.authorize(&h, true).await?;
    check.commit().await?;
    let _gate = if let Ok(key) = cookie(&h, FLOW) {
        app.flows.invalidate(key).await
    } else {
        None
    };
    let (mut tx, actor) = app.authorize(&h, true).await?;
    sqlx::query("DELETE FROM site.sessions WHERE digest=$1")
        .bind(digest(cookie(&h, COOKIE)?.as_bytes()))
        .execute(&mut *tx)
        .await?;
    sqlx::query("INSERT INTO site.audit(actor,role,action,result) VALUES($1,$2,'logout','ended')")
        .bind(actor.id)
        .bind(actor.role)
        .execute(&mut *tx)
        .await?;
    tx.commit().await?;
    // Revocation is authoritative in the database. A late Set-Cookie deletion
    // could erase a newer login from another tab. The next login replaces it.
    Ok(StatusCode::NO_CONTENT.into_response())
}
