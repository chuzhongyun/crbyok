//! The relay never gets a session cookie or a directory listing. Each operation
//! checks both identities and the live binding generation inside PostgreSQL.
use crate::{
    api::Directory,
    digest, random,
    store::{Session, Store, Tx},
    Error, Result,
};
use axum::{
    extract::{Path, State},
    http::{HeaderMap, StatusCode},
    routing::post,
    Json, Router,
};
use remote_web_crypto::device::{Device, Role, Trust};
use serde::Deserialize;
use serde_json::{json, Value};
use std::sync::Arc;
use uuid::Uuid;

#[derive(Deserialize)]
pub struct Request {
    #[serde(default)]
    pub direct: bool,
    pub challenge: Uuid,
    pub response: Vec<u8>,
}

pub(crate) async fn issue(tx: &mut Tx<'_>, id: Uuid, desktop: bool) -> Result<String> {
    let raw = random()?;
    sqlx::query("INSERT INTO tickets(digest,connection_id,desktop) VALUES($1,$2,$3)")
        .bind(digest(&raw))
        .bind(id)
        .bind(desktop)
        .execute(&mut **tx)
        .await?;
    Ok(hex::encode(raw))
}

impl Store {
    pub async fn connect(&self, s: &Session, binding: Uuid, r: Request) -> Result<Uuid> {
        let mut tx = self.0.begin().await?;
        crate::store::lock_remote(&mut tx, s, false).await?;
        let browser = s.browser_id.ok_or(Error::Forbidden)?;
        let nonce:Vec<u8>=sqlx::query_scalar("DELETE FROM challenges WHERE id=$1 AND account_id=$2 AND session_digest=$3 AND expires_at>now() RETURNING nonce")
 .bind(r.challenge).bind(s.account_id).bind(&s.digest).fetch_one(&mut *tx).await?;
        let (noise,signing,proof,scope):(Vec<u8>,Vec<u8>,Option<Vec<u8>>,String)=sqlx::query_as("SELECT noise,signing,proof,scope FROM browsers WHERE id=$1 AND account_id=$2 AND revoked_at IS NULL AND trust_epoch=$3")
 .bind(browser).bind(s.account_id).bind(s.epoch).fetch_one(&mut *tx).await?;
        let d = Device {
            trust: Trust {
                account: *s.account_id.as_bytes(),
                epoch: s.epoch as u64,
                root: s
                    .root
                    .as_deref()
                    .and_then(|k| k.try_into().ok())
                    .ok_or(Error::Forbidden)?,
            },
            role: Role::Browser,
            id: *browser.as_bytes(),
            noise: noise.try_into().map_err(|_| Error::Forbidden)?,
            signing: signing.try_into().map_err(|_| Error::Forbidden)?,
        };
        let grant = match scope.as_str() {
            "account" if proof.as_ref().is_some_and(|p| d.verify(p)) => None,
            "per_binding" if proof.is_none() => {
                let (id,proof,noise,signing,root_proof):(Uuid,Vec<u8>,Vec<u8>,Vec<u8>,Vec<u8>)=sqlx::query_as(
                "SELECT g.id,g.proof,b.noise,b.signing,b.proof FROM browser_grants g JOIN bindings b ON b.id=g.binding_id AND b.browser_grant_v1
                 WHERE g.account_id=$1 AND g.browser_id=$2 AND g.binding_id=$3 AND g.trust_epoch=$4 AND g.revoked_at IS NULL FOR UPDATE")
                .bind(s.account_id).bind(browser).bind(binding).bind(s.epoch).fetch_one(&mut *tx).await?;
                let desktop = Device {
                    trust: d.trust,
                    role: Role::Desktop,
                    id: *binding.as_bytes(),
                    noise: noise.try_into().map_err(|_| Error::Invalid)?,
                    signing: signing.try_into().map_err(|_| Error::Invalid)?,
                };
                let g = remote_web_crypto::browser_grant::Grant {
                    browser: d,
                    desktop,
                    id: *id.as_bytes(),
                };
                if !desktop.verify(&root_proof) || !g.verify(&proof) {
                    return Err(Error::Forbidden);
                }
                Some(id)
            }
            _ => return Err(Error::Forbidden),
        };
        if !d.verify_response(&nonce.try_into().map_err(|_| Error::Invalid)?, &r.response) {
            return Err(Error::Forbidden);
        }
        sqlx::query("DELETE FROM connections WHERE account_id=$1 AND (expires_at<=now() OR (binding_id=$2 AND browser_id=$3))")
 .bind(s.account_id).bind(binding).bind(browser).execute(&mut *tx).await?;
        let allowed:bool=sqlx::query_scalar("SELECT count(*)<32 AND count(*) FILTER(WHERE binding_id=$2)<16 AND count(*) FILTER(WHERE browser_id=$3)<4 FROM connections WHERE account_id=$1")
 .bind(s.account_id).bind(binding).bind(browser).fetch_one(&mut *tx).await?;
        if !allowed {
            return Err(Error::Limit);
        }
        let id = Uuid::new_v4();
        sqlx::query("INSERT INTO connections(id,account_id,session_digest,browser_id,binding_id,trust_epoch,policy_version,generation,grant_id,rtc_attempt)
 SELECT $1,account_id,$2,$3,id,trust_epoch,policy_version,generation,$7, CASE WHEN rtc_v1 AND $8 THEN gen_random_uuid() END FROM bindings WHERE account_id=$4 AND id=$5 AND revoked_at IS NULL AND trust_epoch=$6 AND NOT paused AND last_seen>now()-interval '10 seconds' RETURNING id")
 .bind(id).bind(&s.digest).bind(browser).bind(s.account_id).bind(binding).bind(s.epoch).bind(grant).bind(r.direct).fetch_one(&mut *tx).await?;
        tx.commit().await?;
        Ok(id)
    }
    pub async fn claim(&self, s: &Session, id: Uuid) -> Result<Value> {
        let mut tx = self.0.begin().await?;
        crate::store::lock_remote(&mut tx, s, false).await?;
        let (ready,mut data):(bool,Value)=sqlx::query_as("SELECT ready,jsonb_build_object('id',id,'binding',binding_id,'policy',policy_version,'noise',encode(desktop_noise,'hex'),'signing',encode(owner,'hex'),'proof',encode(desktop_proof,'hex'),'route',route,'grant',grant_id,'scope',browser_scope,'grant_proof',encode(browser_proof,'hex'),'attempt',(SELECT c.rtc_attempt FROM connections c WHERE c.id=live_links.id)) FROM live_links WHERE id=$1 AND session_digest=$2 FOR UPDATE")
 .bind(id).bind(&s.digest).fetch_one(&mut *tx).await?;
        if !ready {
            return Ok(json!({"pending":true}));
        }
        data["ticket"] = json!(issue(&mut tx, id, false).await?);
        tx.commit().await?;
        Ok(data)
    }
}

#[derive(Deserialize)]
#[serde(tag = "action", rename_all = "lowercase", deny_unknown_fields)]
enum Command {
    Consume {
        route: String,
        ticket: String,
        owner: Option<[u8; 32]>,
    },
    Ready {
        id: Uuid,
    },
    Renew {
        id: Uuid,
    },
    Close {
        id: Uuid,
    },
}
async fn relay(
    State((db, key)): State<(Store, String)>,
    headers: HeaderMap,
    Json(cmd): Json<Command>,
) -> Result<String> {
    if headers.get("authorization").map(|h| digest(h.as_bytes())) != Some(digest(key.as_bytes())) {
        return Err(Error::Unauthorized);
    }
    let mut tx = db.0.begin().await?;
    // Use the same lock order as the browser claim and revocation paths.
    let connection = match &cmd {
        Command::Consume { ticket, .. } => {
            if ticket.len() != 64 {
                return Err(Error::Invalid);
            }
            sqlx::query_scalar("SELECT connection_id FROM tickets WHERE digest=$1")
                .bind(digest(&hex::decode(ticket).map_err(|_| Error::Invalid)?))
                .fetch_one(&mut *tx)
                .await?
        }
        Command::Ready { id } | Command::Close { id } | Command::Renew { id } => *id,
    };
    sqlx::query("SELECT id FROM accounts WHERE id=(SELECT account_id FROM connections WHERE id=$1) FOR UPDATE").bind(connection).fetch_one(&mut *tx).await?;
    let id = match cmd {
        Command::Consume {
            route,
            ticket,
            owner,
        } => {
            let bytes = hex::decode(ticket).map_err(|_| Error::Invalid)?;
            if bytes.len() != 32 {
                return Err(Error::Invalid);
            }
            let id:Uuid=sqlx::query_scalar("SELECT l.id FROM live_links l JOIN tickets t ON t.connection_id=l.id
 WHERE t.digest=$1 AND t.desktop=$2 AND t.expires_at>now() AND t.consumed_at IS NULL
 AND l.route=$3 AND NOT l.paired AND ((t.desktop AND l.owner=$4 AND NOT l.ready) OR (NOT t.desktop AND l.ready)) FOR UPDATE")
 .bind(digest(&bytes)).bind(owner.is_some()).bind(route).bind(owner.map(Vec::from)).fetch_one(&mut *tx).await?;
            sqlx::query("UPDATE tickets SET consumed_at=now() WHERE digest=$1 AND consumed_at IS NULL RETURNING digest").bind(digest(&bytes)).fetch_one(&mut *tx).await?;
            if owner.is_none() {
                sqlx::query("UPDATE connections SET paired=true,expires_at=now()+interval '30 seconds' WHERE id=$1").bind(id).execute(&mut *tx).await?;
            }
            id
        }
        Command::Ready { id } => {
            sqlx::query("SELECT id FROM live_links WHERE id=$1 AND NOT ready AND EXISTS(SELECT 1 FROM tickets WHERE connection_id=$1 AND desktop AND consumed_at IS NOT NULL) FOR UPDATE")
 .bind(id).fetch_one(&mut *tx).await?;
            sqlx::query("UPDATE connections SET ready=true WHERE id=$1")
                .bind(id)
                .execute(&mut *tx)
                .await?;
            id
        }
        Command::Renew { id } => {
            let paired: bool =
                sqlx::query_scalar("SELECT paired FROM live_links WHERE id=$1 FOR UPDATE")
                    .bind(id)
                    .fetch_one(&mut *tx)
                    .await?;
            if paired {
                sqlx::query("UPDATE connections SET expires_at=now()+interval '30 seconds' WHERE id=$1 AND expires_at<now()+interval '21 seconds'").bind(id).execute(&mut *tx).await?;
            }
            id
        }
        Command::Close { id } => {
            sqlx::query("DELETE FROM connections WHERE id=$1")
                .bind(id)
                .execute(&mut *tx)
                .await?;
            id
        }
    };
    tx.commit().await?;
    Ok(id.to_string())
}

pub fn internal(db: Store, key: &str) -> Result<Router> {
    if key.len() != 64 || hex::decode(key).is_err() {
        return Err(Error::Invalid);
    }
    Ok(Router::new()
        .route("/internal/v1/relay", post(relay))
        .with_state((db, format!("Bearer {key}"))))
}

type App = State<Arc<Directory>>;
async fn open(
    State(a): App,
    h: HeaderMap,
    Path(binding): Path<Uuid>,
    Json(r): Json<Request>,
) -> Result<Json<Value>> {
    Ok(Json(
        json!({"id":a.db.connect(&a.session(&h,true).await?,binding,r).await?}),
    ))
}
async fn claim(State(a): App, h: HeaderMap, Path(id): Path<Uuid>) -> Result<Json<Value>> {
    Ok(Json(a.db.claim(&a.session(&h, true).await?, id).await?))
}
async fn status(State(a): App, h: HeaderMap, Path(id): Path<Uuid>) -> Result<Json<Value>> {
    let s = a.session(&h, false).await?;
    let ready: bool =
        sqlx::query_scalar("SELECT ready FROM live_links WHERE session_digest=$1 AND id=$2")
            .bind(s.digest)
            .bind(id)
            .fetch_one(&a.db.0)
            .await?;
    Ok(Json(json!({"ready":ready})))
}
async fn cancel(State(a): App, h: HeaderMap, Path(id): Path<Uuid>) -> Result<StatusCode> {
    let s = a.session(&h, true).await?;
    sqlx::query("DELETE FROM connections WHERE session_digest=$1 AND id=$2")
        .bind(s.digest)
        .bind(id)
        .execute(&a.db.0)
        .await?;
    Ok(StatusCode::NO_CONTENT)
}
pub fn browser() -> Router<Arc<Directory>> {
    Router::new()
        .route("/api/v1/computers/{id}/connections", post(open))
        .route("/api/v1/connections/{id}/claim", post(claim))
        .route(
            "/api/v1/connections/{id}",
            axum::routing::delete(cancel).get(status),
        )
}
