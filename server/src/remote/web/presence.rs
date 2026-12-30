use super::{
    binding,
    client::{retry_delay, Socket},
    connection::{self, Link},
    denied,
    identity::random,
    Context,
};
use crate::Result;
use futures_util::{SinkExt, StreamExt};
use remote_web_crypto::{
    device::{Device, Role},
    route,
};
use serde::Deserialize;
use serde_json::{json, Value};
use std::{
    collections::HashMap,
    sync::{atomic::Ordering, Arc},
};
use tokio::{
    task::JoinSet,
    time::{sleep, timeout, Duration},
};
use tokio_tungstenite::tungstenite::Message;
use uuid::Uuid;

#[derive(Deserialize)]
struct Request {
    id: Uuid,
    browser: Uuid,
    policy: i64,
    label: String,
    noise: String,
    signing: String,
    proof: String,
    scope: Option<String>,
    grant: Option<Uuid>,
    attempt: Option<Uuid>,
    pending: bool,
}
#[derive(Deserialize)]
#[serde(untagged)]
enum Event {
    Snapshot {
        generation: u64,
        links: Vec<Request>,
        approvals: Option<super::approvals::Snapshot>,
    },
    Ticket {
        id: Uuid,
        ticket: String,
    },
    Frozen {
        frozen: bool,
    },
    Denied {
        denied: bool,
    },
}
async fn send(s: &mut Socket, v: Value) -> Result<()> {
    timeout(Duration::from_secs(3), s.send(Message::text(v.to_string())))
        .await
        .map_err(|_| denied())?
        .map_err(|_| denied())
}
async fn read<T: serde::de::DeserializeOwned>(s: &mut Socket) -> Result<T> {
    let Some(Ok(Message::Text(t))) = s.next().await else {
        return Err(denied());
    };
    Ok(serde_json::from_str(&t)?)
}
pub(super) fn key(s: &str) -> Result<[u8; 32]> {
    hex::decode(s)
        .map_err(|_| denied())?
        .try_into()
        .map_err(|_| denied())
}
async fn authenticate(
    endpoint: &super::Endpoint,
    identity: &super::Identity,
    b: &crate::storage::WebBinding,
    paused: bool,
) -> Result<Socket> {
    let mut socket = endpoint.socket("presence").await?;
    let greeting: Value = read(&mut socket).await?;
    let nonce = serde_json::from_value(greeting["nonce"].clone())?;
    let response = identity
        .device(b)?
        .respond(&identity.signing, &nonce)
        .ok_or_else(denied)?;
    send(&mut socket,json!({"id":b.id,"credential":identity.credential,"response":response.to_vec(),"policy":b.version,"paused":paused,"browser_grant_v1":true,"rtc_v1":b.grant.direct})).await?;
    Ok(socket)
}
// Pending confirmation is queried by proving the stored keys on the
// original binding. No browser requests are processed on this socket.
async fn probe(store: &crate::storage::Store, b: &crate::storage::WebBinding) -> Result<bool> {
    let endpoint = super::Endpoint::configured()?;
    if b.origin != endpoint.origin || b.issuer != endpoint.issuer {
        return Err(denied());
    }
    let identity = super::Identity::load(store, b).await?;
    let mut socket = authenticate(&endpoint, &identity, b, b.state == "paused").await?;
    match read(&mut socket).await? {
        Event::Snapshot { generation, .. } if generation > 0 => Ok(true),
        Event::Denied { denied: true } => Ok(false),
        _ => Err(denied()),
    }
}
pub(in crate::remote) fn reconcile_pending(
    service: crate::remote::RemoteService,
    b: crate::storage::WebBinding,
) {
    tokio::spawn(async move {
        let store = &service.inner.store;
        let Ok(Ok(confirmed)) = timeout(Duration::from_secs(12), probe(store, &b)).await else {
            return;
        };
        let _op = service.inner.operations.lock().await;
        let Ok(Some(current)) = store.web_binding().await else {
            return;
        };
        if current != b || b.state != "pending" {
            return;
        }
        if confirmed {
            if store.confirm_web_binding(&b.id).await.is_ok() {
                let _ = service.reconcile().await;
            }
        } else {
            let _ = binding::retire(store, &b, false).await;
        }
    });
}
pub(in crate::remote) fn notify_pause(store: crate::storage::Store) {
    tokio::spawn(async move {
        if let Ok(Some(b)) = store.web_binding().await {
            if b.state == "paused" {
                let _ = timeout(Duration::from_secs(8), probe(&store, &b)).await;
            }
        }
    });
}
async fn online(ctx: &Arc<Context>) -> Result<bool> {
    let b = &ctx.binding;
    let desktop = ctx.identity.device(b)?;
    let mut socket = timeout(
        Duration::from_secs(12),
        authenticate(&ctx.endpoint, &ctx.identity, b, false),
    )
    .await
    .map_err(|_| denied())??;
    let mut pending = HashMap::<Uuid, Link>::new();
    let mut jobs = JoinSet::new();
    let mut version = None;
    let mut deadline = tokio::time::Instant::now() + Duration::from_secs(10);
    loop {
        tokio::select! {
        biased;
        _=tokio::time::sleep_until(deadline)=>return Err(denied()),
        Some(done)=jobs.join_next()=>{
        let id:Uuid=done.map_err(|_|denied())?;
        ctx.active.lock().remove(&id);
        send(&mut socket,json!({"action":"close","id":id})).await?;
        },
        msg=read(&mut socket)=>match msg?{
        Event::Frozen{frozen:true}=>return Ok(false),
        Event::Frozen{..}=>return Err(denied()),
        Event::Denied{denied:true}=>return Ok(true),
        Event::Denied{..}=>return Err(denied()),
        Event::Ticket{id,ticket}=>{
        let Some(link)=pending.remove(&id)else{continue};
        let Some((_,stop))=ctx.active.lock().get(&id).cloned()else{continue};
        let task=ctx.clone();
        jobs.spawn(async move{
        let _=connection::run(task,link,ticket,stop.clone()).await;
        stop.cancel();id
        });
        },
        Event::Snapshot{generation,links,approvals}=>{
        if generation==0||version.replace(generation).is_some_and(|v|v!=generation)||links.len()>16{return Err(denied())}
        deadline=tokio::time::Instant::now()+Duration::from_secs(10);
        ctx.online.store(true,Ordering::Release);
        send(&mut socket,json!({"action":"alive"})).await?;
        let commands=ctx.approvals.lock().snapshot(approvals,desktop,generation,b.version)?;
        for cmd in commands{send(&mut socket,cmd).await?}
        ctx.active.lock().retain(|id,(_,stop)|{
        if links.iter().any(|r|r.id==*id){true}else{stop.cancel();false}
        });
        pending.retain(|id,_|links.iter().any(|r|r.id==*id));
        for r in links{
        if !r.pending||ctx.active.lock().contains_key(&r.id){continue}
        let peer=Device{trust:desktop.trust,role:Role::Browser,id:*r.browser.as_bytes(),noise:key(&r.noise)?,signing:key(&r.signing)?};
        let proof=hex::decode(&r.proof).map_err(|_|denied())?;
        let valid=match (r.scope.as_deref(),r.grant){
         (Some("account")|None,None)=>peer.verify(&proof),
         (Some("per_binding"),Some(id))=>remote_web_crypto::browser_grant::Grant{browser:peer,desktop,id:*id.as_bytes()}.verify(&proof),
         _=>false,
        };
        if r.policy!=b.version|| !valid{
        send(&mut socket,json!({"action":"close","id":r.id})).await?;continue
        }
        let salt=random()?;
        let addr=route::address(&ctx.identity.signing,&salt);
        let sig=desktop.respond(&ctx.identity.signing,&route::commitment(r.id.as_bytes(),&addr)).ok_or_else(denied)?;
        ctx.active.lock().insert(r.id,(r.label.clone(),ctx.stop.child_token()));
        pending.insert(r.id,Link{id:r.id,peer,salt,name:r.label,grant:r.grant,attempt:r.attempt});
        send(&mut socket,json!({"action":"accept","id":r.id,"route":addr,"signature":sig.to_vec()})).await?;
        }
        }
        }
        }
    }
}
pub(super) async fn run(ctx: Arc<Context>) {
    let mut failures = 0;
    loop {
        let outcome =
            tokio::select! {biased;_=ctx.stop.cancelled()=>return,result=online(&ctx)=>result};
        *ctx.approvals.lock() = Default::default();
        ctx.disconnect(None);
        ctx.active.lock().clear();
        if ctx.online.swap(false, Ordering::AcqRel) {
            failures = 0;
        }
        if matches!(outcome, Ok(false)) {
            // Retain the machine credential so a fresh MFA login can reset trust.
            let _ = ctx.store.pause_web(true).await;
            return;
        }
        if matches!(outcome, Ok(true)) {
            let _ = binding::retire(&ctx.store, &ctx.binding, false).await;
            return;
        }
        tokio::select! {_=ctx.stop.cancelled()=>return,_=sleep(retry_delay(failures))=>{}}
        failures = failures.saturating_add(1);
    }
}
