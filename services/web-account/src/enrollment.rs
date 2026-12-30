//! Per-computer enrollment. All transitions serialize on the account before the request.
use crate::{
    api::Directory,
    digest, random,
    store::{audit, lock, Session, Store, Tx},
    Error, Result,
};
use axum::{
    extract::{Path, State},
    http::{HeaderMap, StatusCode},
    routing::{delete, get, post},
    Json, Router,
};
use remote_web_crypto::{
    browser_grant::{Attempt, Grant},
    device::{Device, Role, Trust},
};
use serde::Deserialize;
use serde_json::{json, Value};
use std::sync::Arc;
use uuid::Uuid;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Applicant {
    pub browser: Uuid,
    pub label: String,
    pub noise: [u8; 32],
    pub signing: [u8; 32],
}
#[derive(sqlx::FromRow)]
struct Record {
    id: Uuid,
    account_id: Uuid,
    binding_id: Uuid,
    browser_id: Uuid,
    noise: Vec<u8>,
    signing: Vec<u8>,
    label: String,
    nonce: Vec<u8>,
    generation: i64,
    policy_version: i64,
    expires_ms: i64,
    trust_epoch: i64,
    state: String,
    proof: Option<Vec<u8>>,
    decision: Option<Vec<u8>>,
    root: Vec<u8>,
    desktop_noise: Vec<u8>,
    desktop_signing: Vec<u8>,
    desktop_proof: Vec<u8>,
}
fn fixed(v: &[u8]) -> Result<[u8; 32]> {
    v.try_into().map_err(|_| Error::Invalid)
}
impl Record {
    fn attempt(&self) -> Result<Attempt> {
        let trust = Trust {
            account: *self.account_id.as_bytes(),
            epoch: self.trust_epoch as u64,
            root: fixed(&self.root)?,
        };
        let desktop = Device {
            trust,
            role: Role::Desktop,
            id: *self.binding_id.as_bytes(),
            noise: fixed(&self.desktop_noise)?,
            signing: fixed(&self.desktop_signing)?,
        };
        let browser = Device {
            trust,
            role: Role::Browser,
            id: *self.browser_id.as_bytes(),
            noise: fixed(&self.noise)?,
            signing: fixed(&self.signing)?,
        };
        let grant = Grant {
            desktop,
            browser,
            id: *self.id.as_bytes(),
        };
        if !grant.valid() || !desktop.verify(&self.desktop_proof) {
            return Err(Error::Forbidden);
        }
        Ok(Attempt {
            grant,
            nonce: fixed(&self.nonce)?,
            generation: self.generation as u64,
            policy: self.policy_version as u64,
            expires_ms: self.expires_ms as u64,
        })
    }
    fn view(&self) -> Value {
        json!({"id":self.id,"binding":self.binding_id,"browser":self.browser_id,"nonce":self.nonce,
        "generation":self.generation,"policy":self.policy_version,"expires_ms":self.expires_ms,"state":self.state,
        "noise":self.desktop_noise,"signing":self.desktop_signing,"desktop_proof":self.desktop_proof,"proof":self.proof,"decision":self.decision})
    }
}

async fn record(
    tx: &mut Tx<'_>,
    account: Uuid,
    id: Uuid,
    session: Option<&[u8]>,
) -> Result<Record> {
    let row=sqlx::query_as::<_,Record>("SELECT r.id,r.account_id,r.binding_id,r.browser_id,r.noise,r.signing,r.label,r.nonce,r.generation,r.policy_version,r.expires_ms,r.trust_epoch,r.proof,r.decision,
      CASE WHEN r.state IN ('pending','approved') AND
        (r.expires_ms<=extract(epoch from clock_timestamp())*1000 OR d.revoked_at IS NOT NULL OR d.paused OR d.generation<>r.generation
        OR d.policy_version<>r.policy_version OR NOT d.browser_grant_v1 OR d.last_seen IS NULL OR d.last_seen<=now()-interval '10 seconds') THEN 'expired' ELSE r.state END AS state,
      a.trust_public_key AS root,d.noise AS desktop_noise,d.signing AS desktop_signing,d.proof AS desktop_proof
      FROM browser_requests r JOIN accounts a ON a.id=r.account_id AND a.state='active' AND a.trust_epoch=r.trust_epoch
      JOIN bindings d ON d.id=r.binding_id AND d.trust_epoch=r.trust_epoch
      JOIN web_sessions w ON w.id_digest=r.session_digest AND site.permitted(a.issuer,a.subject,w.auth_time,true) AND w.session_epoch=a.session_epoch AND w.expires_at>now() AND w.idle_until>now()
      WHERE r.id=$1 AND r.account_id=$2 AND ($3::bytea IS NULL OR r.session_digest=$3) FOR UPDATE OF r,d")
      .bind(id).bind(account).bind(session).fetch_one(&mut **tx).await?;
    Ok(row)
}
impl Store {
    pub async fn apply_browser(
        &self,
        s: &Session,
        binding: Uuid,
        mut input: Applicant,
    ) -> Result<Value> {
        if input.label.trim().is_empty()
            || input.label.chars().count() > 64
            || input.label.chars().any(char::is_control)
            || input.browser.is_nil()
        {
            return Err(Error::Invalid);
        }
        let mut tx = self.0.begin().await?;
        crate::store::lock_remote(&mut tx, s, true).await?;
        if let Some(current) = s.browser_id {
            if current != input.browser {
                return Err(Error::Forbidden);
            }
            input.label=sqlx::query_scalar("SELECT label FROM browsers WHERE id=$1 AND account_id=$2 AND noise=$3 AND signing=$4 AND scope='per_binding' AND revoked_at IS NULL AND trust_epoch=$5 FOR UPDATE")
              .bind(current).bind(s.account_id).bind(input.noise.as_slice()).bind(input.signing.as_slice()).bind(s.epoch).fetch_one(&mut *tx).await?;
        }
        sqlx::query("UPDATE browser_requests SET state='expired' WHERE account_id=$1 AND state IN ('pending','approved') AND expires_ms<=extract(epoch from now())*1000")
            .bind(s.account_id).execute(&mut *tx).await?;
        let allowed:bool=sqlx::query_scalar("SELECT count(*) FILTER(WHERE state IN ('pending','approved'))<3 AND count(*)<15 AND count(*) FILTER(WHERE binding_id=$2)<6 AND count(*) FILTER(WHERE session_digest=$3)<10 FROM browser_requests WHERE account_id=$1 AND expires_ms>extract(epoch from now())*1000-180000")
            .bind(s.account_id).bind(binding).bind(&s.digest).fetch_one(&mut *tx).await?;
        if !allowed {
            return Err(Error::Limit);
        }
        let id = Uuid::new_v4();
        sqlx::query("INSERT INTO browser_requests(id,account_id,binding_id,session_digest,browser_id,label,noise,signing,nonce,generation,policy_version,trust_epoch,expires_ms)
           SELECT $1,account_id,id,$2,$3,$4,$5,$6,$7,generation,policy_version,trust_epoch,floor(extract(epoch from now())*1000)+120000 FROM bindings
           WHERE account_id=$8 AND id=$9 AND browser_grant_v1 AND trust_epoch=$10 AND NOT paused AND revoked_at IS NULL AND last_seen>now()-interval '10 seconds'
           AND NOT EXISTS(SELECT 1 FROM browser_grants WHERE browser_id=$3 AND binding_id=$9 AND revoked_at IS NULL) RETURNING id")
           .bind(id).bind(&s.digest).bind(input.browser).bind(input.label.trim()).bind(input.noise.as_slice()).bind(input.signing.as_slice()).bind(random()?.as_slice())
           .bind(s.account_id).bind(binding).bind(s.epoch).fetch_one(&mut *tx).await?;
        let row = record(&mut tx, s.account_id, id, Some(&s.digest)).await?;
        row.attempt()?;
        audit(&mut tx, s.account_id, "browser_requested", Some(binding)).await?;
        tx.commit().await?;
        Ok(row.view())
    }
    pub async fn decide_browser(
        &self,
        desktop: &Device,
        generation: i64,
        id: Uuid,
        approve: bool,
        proof: &[u8],
        decision: &[u8],
    ) -> Result<()> {
        let mut tx = self.0.begin().await?;
        let account = Uuid::from_bytes(desktop.trust.account);
        sqlx::query("SELECT id FROM accounts WHERE id=$1 AND state='active' FOR UPDATE")
            .bind(account)
            .fetch_one(&mut *tx)
            .await?;
        let row = record(&mut tx, account, id, None).await?;
        let a = row.attempt()?;
        if row.generation != generation
            || a.grant.desktop != *desktop
            || !a.verify(approve, decision)
            || (approve && !a.grant.verify(proof))
            || (!approve && !proof.is_empty())
        {
            return Err(Error::Forbidden);
        }
        let state = if approve { "approved" } else { "rejected" };
        if row.state == state {
            return Ok(());
        }
        if row.state != "pending" {
            return Err(Error::Conflict);
        }
        sqlx::query("UPDATE browser_requests SET state=$2,proof=$3,decision=$4 WHERE id=$1 AND expires_ms>extract(epoch from clock_timestamp())*1000 RETURNING id")
          .bind(id).bind(state).bind(approve.then_some(proof)).bind(decision).fetch_one(&mut *tx).await?;
        audit(
            &mut tx,
            account,
            if approve {
                "browser_approved"
            } else {
                "browser_rejected"
            },
            Some(row.binding_id),
        )
        .await?;
        tx.commit().await?;
        Ok(())
    }
    pub async fn finish_browser(&self, s: &Session, id: Uuid, response: &[u8]) -> Result<String> {
        let mut tx = self.0.begin().await?;
        crate::store::lock_remote(&mut tx, s, true).await?;
        let row = record(&mut tx, s.account_id, id, Some(&s.digest)).await?;
        let a = row.attempt()?;
        if row.state != "approved"
            || !a.verify(true, row.decision.as_deref().ok_or(Error::Forbidden)?)
            || !a
                .grant
                .verify(row.proof.as_deref().ok_or(Error::Forbidden)?)
            || !a
                .grant
                .browser
                .verify_response(&a.commitment(true), response)
        {
            return Err(Error::Forbidden);
        }
        if let Some(current) = s.browser_id {
            if current != row.browser_id {
                return Err(Error::Forbidden);
            }
            sqlx::query("SELECT id FROM browsers WHERE id=$1 AND account_id=$2 AND scope='per_binding' AND revoked_at IS NULL AND noise=$3 AND signing=$4 FOR UPDATE")
                .bind(current).bind(s.account_id).bind(&row.noise).bind(&row.signing).fetch_one(&mut *tx).await?;
        } else {
            sqlx::query("INSERT INTO browsers(account_id,id,trust_epoch,noise,signing,label,scope) VALUES($1,$2,$3,$4,$5,$6,'per_binding')")
             .bind(s.account_id).bind(row.browser_id).bind(s.epoch).bind(&row.noise).bind(&row.signing).bind(&row.label).execute(&mut *tx).await?;
        }
        sqlx::query("UPDATE browser_requests SET state='consumed' WHERE id=$1 AND state='approved' AND expires_ms>extract(epoch from clock_timestamp())*1000 RETURNING id").bind(id).fetch_one(&mut *tx).await?;
        sqlx::query("INSERT INTO browser_grants(id,account_id,browser_id,binding_id,trust_epoch,proof) VALUES($1,$2,$3,$4,$5,$6)")
            .bind(id).bind(s.account_id).bind(row.browser_id).bind(row.binding_id).bind(s.epoch).bind(&row.proof).execute(&mut *tx).await?;
        let token = hex::encode(random()?);
        sqlx::query("DELETE FROM challenges WHERE session_digest=$1")
            .bind(&s.digest)
            .execute(&mut *tx)
            .await?;
        sqlx::query("UPDATE browser_requests SET state='cancelled' WHERE session_digest=$1 AND state IN ('pending','approved') AND browser_id<>$2").bind(&s.digest).bind(row.browser_id).execute(&mut *tx).await?;
        sqlx::query("UPDATE web_sessions SET browser_id=$1,id_digest=$2 WHERE id_digest=$3")
            .bind(row.browser_id)
            .bind(digest(token.as_bytes()))
            .bind(&s.digest)
            .execute(&mut *tx)
            .await?;
        audit(
            &mut tx,
            s.account_id,
            "browser_granted",
            Some(row.binding_id),
        )
        .await?;
        tx.commit().await?;
        Ok(token)
    }
    pub async fn revoke_grant(&self, s: &Session, browser: Uuid, binding: Uuid) -> Result<()> {
        let mut tx = self.0.begin().await?;
        lock(&mut tx, s, true).await?;
        if !s.global && s.browser_id != Some(browser) {
            return Err(Error::Forbidden);
        }
        let grant=sqlx::query_scalar("SELECT id FROM browser_grants WHERE account_id=$1 AND binding_id=$2 AND browser_id=$3 AND revoked_at IS NULL FOR UPDATE")
         .bind(s.account_id).bind(binding).bind(browser).fetch_one(&mut *tx).await?;
        revoke(&mut tx, s.account_id, binding, grant).await?;
        tx.commit().await?;
        Ok(())
    }
}
pub(crate) async fn revoke(
    tx: &mut Tx<'_>,
    account: Uuid,
    binding: Uuid,
    grant: Uuid,
) -> Result<()> {
    let browser:Uuid=sqlx::query_scalar("UPDATE browser_grants SET revoked_at=now() WHERE id=$1 AND binding_id=$2 AND account_id=$3 AND revoked_at IS NULL RETURNING browser_id")
        .bind(grant).bind(binding).bind(account).fetch_one(&mut **tx).await?;
    sqlx::query("DELETE FROM connections WHERE grant_id=$1")
        .bind(grant)
        .execute(&mut **tx)
        .await?;
    sqlx::query("UPDATE browser_requests SET state='cancelled' WHERE binding_id=$1 AND browser_id=$2 AND state IN ('pending','approved')").bind(binding).bind(browser).execute(&mut **tx).await?;
    audit(tx, account, "browser_grant_removed", Some(binding)).await
}
type App = State<Arc<Directory>>;
async fn create(
    State(a): App,
    h: HeaderMap,
    Path(binding): Path<Uuid>,
    Json(input): Json<Applicant>,
) -> Result<Json<Value>> {
    Ok(Json(
        a.db.apply_browser(&a.session(&h, true).await?, binding, input)
            .await?,
    ))
}
async fn status(State(a): App, h: HeaderMap, Path(id): Path<Uuid>) -> Result<Json<Value>> {
    let s = a.session(&h, false).await?;
    let mut tx = a.db.0.begin().await?;
    let row = record(&mut tx, s.account_id, id, Some(&s.digest)).await?;
    tx.commit().await?;
    Ok(Json(row.view()))
}
async fn cancel(State(a): App, h: HeaderMap, Path(id): Path<Uuid>) -> Result<StatusCode> {
    let s = a.session(&h, true).await?;
    let mut tx = a.db.0.begin().await?;
    lock(&mut tx, &s, false).await?;
    sqlx::query("UPDATE browser_requests SET state='cancelled' WHERE id=$1 AND session_digest=$2 AND state IN ('pending','approved') RETURNING id").bind(id).bind(&s.digest).fetch_one(&mut *tx).await?;
    tx.commit().await?;
    Ok(StatusCode::NO_CONTENT)
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Finish {
    response: Vec<u8>,
}
async fn finish(
    State(a): App,
    h: HeaderMap,
    Path(id): Path<Uuid>,
    Json(input): Json<Finish>,
) -> Result<axum::response::Response> {
    let s = a.session(&h, true).await?;
    let token = a.db.finish_browser(&s, id, &input.response).await?;
    crate::api::renew(&token, s.remembered)
}
async fn remove(
    State(a): App,
    h: HeaderMap,
    Path((browser, binding)): Path<(Uuid, Uuid)>,
) -> Result<StatusCode> {
    a.db.revoke_grant(&a.session(&h, true).await?, browser, binding)
        .await?;
    Ok(StatusCode::NO_CONTENT)
}
pub fn router() -> Router<Arc<Directory>> {
    Router::new()
        .route("/api/v1/computers/{id}/browser-requests", post(create))
        .route("/api/v1/browser-requests/{id}", get(status).delete(cancel))
        .route("/api/v1/browser-requests/{id}/finish", post(finish))
        .route(
            "/api/v1/browsers/{browser}/grants/{binding}",
            delete(remove),
        )
}
