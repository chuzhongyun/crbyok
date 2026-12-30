//! A desktop owns one generation at a time. A stale socket cannot renew,
//! accept a request, or mark its successor offline.
use crate::{digest, random, store::Store, tickets::issue, Error, Result};
use axum::{
    extract::{
        ws::{Message, WebSocket, WebSocketUpgrade},
        State,
    },
    http::HeaderMap,
    response::{IntoResponse, Response},
    routing::get,
    Router,
};
use remote_web_crypto::device::{Device, Role, Trust};
use serde::Deserialize;
use serde_json::{json, Value};
use sqlx::FromRow;
use tokio::time::{timeout, Duration, Instant};
use uuid::Uuid;

#[derive(Deserialize)]
struct Hello {
    id: Uuid,
    credential: [u8; 32],
    response: Vec<u8>,
    policy: i64,
    paused: bool,
    #[serde(default)]
    browser_grant_v1: bool,
    #[serde(default)]
    rtc_v1: bool,
}
#[derive(Deserialize)]
#[serde(tag = "action", rename_all = "lowercase")]
enum Action {
    Alive,
    #[serde(rename = "browser_decision")]
    Decision {
        id: Uuid,
        approve: bool,
        proof: Vec<u8>,
        decision: Vec<u8>,
    },
    #[serde(rename = "revoke_grant")]
    Revoke {
        id: Uuid,
    },
    Accept {
        id: Uuid,
        route: String,
        signature: Vec<u8>,
    },
    Close {
        id: Uuid,
    },
}
#[derive(FromRow)]
struct Binding {
    frozen: bool,
    account_id: Uuid,
    trust_epoch: i64,
    root: Vec<u8>,
    noise: Vec<u8>,
    signing: Vec<u8>,
    proof: Vec<u8>,
}
struct Online {
    approvals: bool,
    id: Uuid,
    generation: i64,
    device: Device,
    hash: Vec<u8>,
}
impl Store {
    async fn online(&self, hello: Hello, nonce: [u8; 32]) -> Result<Online> {
        let mut tx = self.0.begin().await?;
        let hash = digest(&hello.credential);
        let b:Binding=sqlx::query_as("SELECT a.state='frozen' AS frozen,b.account_id,b.trust_epoch,a.trust_public_key AS root,b.noise,b.signing,b.proof FROM bindings b JOIN accounts a ON b.account_id=a.id
 WHERE b.id=$1 AND b.credential_digest=$2 AND site.permitted(a.issuer,a.subject,NULL,true) AND a.state IN ('active','frozen') AND a.trust_epoch=b.trust_epoch AND b.revoked_at IS NULL AND b.policy_version<=$3 FOR UPDATE")
 .bind(hello.id).bind(&hash).bind(hello.policy).fetch_one(&mut *tx).await?;
        let device = Device {
            trust: Trust {
                account: *b.account_id.as_bytes(),
                epoch: b.trust_epoch as u64,
                root: b.root.try_into().map_err(|_| Error::Forbidden)?,
            },
            role: Role::Desktop,
            id: *hello.id.as_bytes(),
            noise: b.noise.try_into().map_err(|_| Error::Forbidden)?,
            signing: b.signing.try_into().map_err(|_| Error::Forbidden)?,
        };
        if !device.verify(&b.proof) || !device.verify_response(&nonce, &hello.response) {
            return Err(Error::Forbidden);
        }
        if b.frozen {
            return Err(Error::Conflict);
        }
        let approvals = hello.browser_grant_v1
            && !hello.paused
            && std::env::var("WEB_BROWSER_APPROVAL").as_deref() == Ok("1");
        let direct =
            hello.rtc_v1 && !hello.paused && std::env::var("WEB_RTC").as_deref() == Ok("1");
        let generation=sqlx::query_scalar("UPDATE bindings SET last_seen=now(),generation=generation+1,policy_version=$2,paused=$3,browser_grant_v1=$4,rtc_v1=$5 WHERE id=$1 RETURNING generation")
 .bind(hello.id).bind(hello.policy).bind(hello.paused).bind(approvals).bind(direct).fetch_one(&mut *tx).await?;
        sqlx::query("DELETE FROM connections WHERE binding_id=$1")
            .bind(hello.id)
            .execute(&mut *tx)
            .await?;
        sqlx::query("UPDATE browser_requests SET state='expired' WHERE binding_id=$1 AND state IN ('pending','approved')").bind(hello.id).execute(&mut *tx).await?;
        tx.commit().await?;
        Ok(Online {
            approvals,
            id: hello.id,
            generation,
            device,
            hash,
        })
    }
    async fn snapshot(&self, o: &Online) -> Result<Value> {
        sqlx::query("UPDATE bindings SET last_seen=now() FROM accounts a WHERE bindings.id=$1 AND generation=$2 AND credential_digest=$3 AND bindings.account_id=a.id AND a.state='active' AND site.permitted(a.issuer,a.subject,NULL,true) AND a.trust_epoch=bindings.trust_epoch RETURNING bindings.id")
 .bind(o.id).bind(o.generation).bind(&o.hash).fetch_one(&self.0).await?;
        let links:Vec<Value>=sqlx::query_scalar("SELECT jsonb_build_object('id',id,'browser',browser_id,'policy',policy_version,'label',browser_label,'noise',encode(browser_noise,'hex'),'signing',encode(browser_signing,'hex'),'proof',encode(browser_proof,'hex'),'pending',route IS NULL,'scope',browser_scope,'grant',grant_id,'attempt',(SELECT c.rtc_attempt FROM connections c WHERE c.id=live_links.id)) FROM live_links WHERE binding_id=$1 AND generation=$2 ORDER BY id LIMIT 16")
 .bind(o.id).bind(o.generation).fetch_all(&self.0).await?;
        let mut result = json!({"generation":o.generation,"links":links});
        if o.approvals {
            let requests:Vec<Value>=sqlx::query_scalar("SELECT jsonb_build_object('id',r.id,'browser',r.browser_id,'label',r.label,'noise',encode(r.noise,'hex'),'signing',encode(r.signing,'hex'),'nonce',encode(r.nonce,'hex'),'expires_ms',r.expires_ms,'policy',r.policy_version)
            FROM browser_requests r JOIN web_sessions w ON w.id_digest=r.session_digest JOIN accounts a ON a.id=r.account_id AND a.session_epoch=w.session_epoch AND site.permitted(a.issuer,a.subject,w.auth_time,true)
            WHERE r.binding_id=$1 AND r.generation=$2 AND r.state='pending' AND r.expires_ms>extract(epoch from now())*1000 AND w.expires_at>now() AND w.idle_until>now() ORDER BY r.expires_ms LIMIT 3")
          .bind(o.id).bind(o.generation).fetch_all(&self.0).await?;
            let grants:Vec<Value>=sqlx::query_scalar("SELECT jsonb_build_object('id',g.id,'name',b.label) FROM browser_grants g JOIN browsers b ON b.id=g.browser_id WHERE g.binding_id=$1 AND b.revoked_at IS NULL AND g.revoked_at IS NULL ORDER BY g.approved_at DESC LIMIT 64")
           .bind(o.id).fetch_all(&self.0).await?;
            result["approvals"] =
                json!({"type":"browser_grant_v1","requests":requests,"grants":grants});
        }
        Ok(result)
    }
    async fn action(&self, o: &Online, cmd: Action) -> Result<Option<Value>> {
        match cmd {
            Action::Decision {
                id,
                approve,
                proof,
                decision,
            } if o.approvals => {
                match self
                    .decide_browser(&o.device, o.generation, id, approve, &proof, &decision)
                    .await
                {
                    Ok(()) | Err(Error::Conflict | Error::Missing) => Ok(None),
                    Err(e) => Err(e),
                }
            }
            Action::Revoke { id } if o.approvals => {
                let account = Uuid::from_bytes(o.device.trust.account);
                let mut tx = self.0.begin().await?;
                sqlx::query("SELECT id FROM accounts WHERE id=$1 AND state='active' FOR UPDATE")
                    .bind(account)
                    .fetch_one(&mut *tx)
                    .await?;
                sqlx::query("SELECT id FROM bindings WHERE id=$1 AND generation=$2 AND credential_digest=$3 AND revoked_at IS NULL AND browser_grant_v1 FOR UPDATE").bind(o.id).bind(o.generation).bind(&o.hash).fetch_one(&mut *tx).await?;
                match crate::enrollment::revoke(&mut tx, account, o.id, id).await {
                    Ok(()) => tx.commit().await?,
                    Err(Error::Missing) => (),
                    Err(e) => return Err(e),
                }
                Ok(None)
            }
            Action::Decision { .. } | Action::Revoke { .. } => Err(Error::Forbidden),
            Action::Alive => Ok(None),
            Action::Close { id } => {
                sqlx::query(
                    "DELETE FROM connections WHERE id=$1 AND binding_id=$2 AND generation=$3",
                )
                .bind(id)
                .bind(o.id)
                .bind(o.generation)
                .execute(&self.0)
                .await?;
                Ok(None)
            }
            Action::Accept {
                id,
                route,
                signature,
            } => {
                if route.len() != 64
                    || hex::decode(&route).is_err()
                    || !o.device.verify_response(
                        &remote_web_crypto::route::commitment(id.as_bytes(), &route),
                        &signature,
                    )
                {
                    return Err(Error::Invalid);
                }
                let mut tx = self.0.begin().await?;
                sqlx::query("SELECT id FROM accounts WHERE id=$1 FOR UPDATE")
                    .bind(Uuid::from_bytes(o.device.trust.account))
                    .fetch_one(&mut *tx)
                    .await?;
                let live=sqlx::query("SELECT id FROM live_links WHERE id=$1 AND binding_id=$2 AND generation=$3 AND route IS NULL FOR UPDATE")
 .bind(id).bind(o.id).bind(o.generation).fetch_optional(&mut *tx).await?;
                if live.is_none() {
                    return Ok(None);
                }
                sqlx::query("UPDATE connections SET route=$1 WHERE id=$2")
                    .bind(&route)
                    .bind(id)
                    .execute(&mut *tx)
                    .await?;
                let ticket = issue(&mut tx, id, true).await?;
                tx.commit().await?;
                Ok(Some(json!({"id":id,"ticket":ticket})))
            }
        }
    }
}
async fn send(s: &mut WebSocket, data: Value) -> Result<()> {
    timeout(
        Duration::from_secs(2),
        s.send(Message::Text(data.to_string().into())),
    )
    .await
    .map_err(|_| Error::Unavailable)?
    .map_err(|_| Error::Unavailable)
}
async fn recv<T: serde::de::DeserializeOwned>(s: &mut WebSocket) -> Result<T> {
    let Some(Ok(Message::Text(t))) = s.recv().await else {
        return Err(Error::Invalid);
    };
    serde_json::from_str(&t).map_err(|_| Error::Invalid)
}
async fn serve(mut s: WebSocket, db: Store, health: Option<crate::events::Health>) -> Result<()> {
    let nonce = random()?;
    send(&mut s, json!({"nonce":nonce})).await?;
    let hello = timeout(Duration::from_secs(5), recv(&mut s))
        .await
        .map_err(|_| Error::Unavailable)??;
    let o = match db.online(hello, nonce).await {
        Ok(o) => o,
        Err(e) => {
            if matches!(e, Error::Conflict) {
                send(&mut s, json!({"frozen":true})).await?;
            }
            if matches!(e, Error::Missing | Error::Forbidden) {
                send(&mut s, json!({"denied":true})).await?
            }
            return Err(e);
        }
    };
    let mut beat = tokio::time::interval(Duration::from_millis(750));
    beat.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
    let mut last = Instant::now();
    let mut count = 0;
    let result: Result<()> = async {
        loop {
            tokio::select! {
            biased;
            _=beat.tick()=>{
            if health.as_ref().is_some_and(|h|!h.ready()){return Err(Error::Unavailable)}
            if last.elapsed()>Duration::from_secs(8){return Err(Error::Unavailable)}
            count=0;
            send(&mut s,db.snapshot(&o).await?).await?;
            },
            msg=recv(&mut s)=>{
            count+=1;
            if count>48{return Err(Error::Limit)}
            last=Instant::now();
            if let Some(data)=db.action(&o,msg?).await?{send(&mut s,data).await?}
            }
            }
        }
    }
    .await;
    let _ = sqlx::query("UPDATE bindings SET last_seen=NULL WHERE id=$1 AND generation=$2")
        .bind(o.id)
        .bind(o.generation)
        .execute(&db.0)
        .await;
    result
}
async fn upgrade(
    State(db): State<Store>,
    ws: WebSocketUpgrade,
    h: HeaderMap,
    health: Option<axum::Extension<crate::events::Health>>,
) -> Result<Response> {
    if h.contains_key("origin") {
        return Err(Error::Forbidden);
    }
    Ok(ws
        .max_frame_size(8192)
        .max_message_size(8192)
        .on_upgrade(move |s| async move {
            let _ = serve(s, db, health.map(|h| h.0)).await;
        })
        .into_response())
}
pub fn router(db: Store) -> Router {
    Router::new()
        .route("/v1/presence", get(upgrade))
        .with_state(db)
}
