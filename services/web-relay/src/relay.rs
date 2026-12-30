use crate::{
    limits::{Permit, Window},
    routes, Gateway,
};
use axum::extract::ws::{Message, WebSocket};
use futures_util::{
    stream::{SplitSink, SplitStream},
    SinkExt, StreamExt,
};
use std::sync::atomic::Ordering::Relaxed;
use tokio::time::{interval_at, timeout, Instant, Interval, MissedTickBehavior};

fn heartbeat(g: &Gateway) -> Interval {
    let mut tick = interval_at(Instant::now() + g.cfg.heartbeat, g.cfg.heartbeat);
    tick.set_missed_tick_behavior(MissedTickBehavior::Skip);
    tick
}
async fn hello(g: &Gateway, s: &mut WebSocket) -> Option<Message> {
    timeout(g.cfg.hello, s.recv()).await.ok()??.ok()
}
async fn send(g: &Gateway, s: &mut WebSocket, m: Message) -> Option<()> {
    timeout(g.cfg.write, s.send(m)).await.ok()?.ok()
}
pub(super) async fn serve(
    g: &Gateway,
    mut s: WebSocket,
    permit: Permit,
    browser: bool,
) -> Option<()> {
    let authority = g.cfg.authority.as_ref()?;
    if browser {
        let Message::Text(route) = hello(g, &mut s).await? else {
            return None;
        };
        if route.len() == 128 && route.as_bytes().iter().all(u8::is_ascii_hexdigit) {
            let (route, ticket) = route.split_at(64);
            if let Some(connection) = authority.consume(route, ticket, None).await {
                if let Some(tx) = g.routes.claim(route, &connection) {
                    return tx.send((s, permit)).ok();
                }
            }
        }
        send(g, &mut s, Message::Text("unavailable".into())).await?;
        return None;
    }
    let mut challenge = [0u8; 32];
    getrandom::fill(&mut challenge).ok()?;
    send(g, &mut s, Message::Binary(challenge.to_vec().into())).await?;
    let Message::Binary(proof) = hello(g, &mut s).await? else {
        return None;
    };
    if proof.len() != 160 {
        return None;
    }
    let (route, owner) = routes::verify(&challenge, &proof[..128])?;
    let connection = authority
        .consume(&route, &hex::encode(&proof[128..]), Some(owner))
        .await?;
    let pair = async {
        let (lease, mut waiting) =
            g.routes
                .register(&route, &connection, owner, g.cfg.per_device, &g.shutdown)?;
        authority.update(&connection, "ready").await?;
        send(g, &mut s, Message::Text(route.into())).await?;
        let mut tick = heartbeat(g);
        let mut pending = 0;
        let mut rate = Window::default();
        let (client, _client_permit) = loop {
            tokio::select! {
                biased;
                _=lease.stop.cancelled()=>return Some(()),
                peer=&mut waiting=>break peer.ok()?,
                _=tick.tick()=>{
                    if pending==3{return None;}
                    pending+=1;
                    send(g,&mut s,Message::Ping(Default::default())).await?;
                },
                next=s.next()=>match next?.ok()?{
                    Message::Pong(_) if rate.allow(1,16,16)=>pending=0,
                    _=>return None,
                }
            }
        };
        g.metrics.pairs.fetch_add(1, Relaxed);
        let last_data = parking_lot::Mutex::new(Instant::now());
        let (a_tx, a_rx) = s.split();
        let (b_tx, b_rx) = client.split();
        tokio::select! {
            biased;
            _=lease.stop.cancelled()=>Some(()),
            _=forward(g,a_rx,b_tx,&last_data)=>Some(()),
            _=forward(g,b_rx,a_tx,&last_data)=>Some(()),
        }
    };
    let done = tokio::select! {biased; _=authority.watch(&connection)=>None, result=pair=>result};
    let _ = authority.update(&connection, "close").await;
    done
}

// Each direction has one in-flight frame. Do not read the next frame until
// this sink is writable. The opposite direction can still carry control data.
async fn forward(
    g: &Gateway,
    mut from: SplitStream<WebSocket>,
    mut to: SplitSink<WebSocket, Message>,
    last_data: &parking_lot::Mutex<Instant>,
) -> Option<()> {
    let mut tick = heartbeat(g);
    let mut pending = 0;
    let mut rate = Window::default();
    loop {
        let frame = tokio::select! {
            _=tick.tick()=>{
                if pending==3 || last_data.lock().elapsed()>=g.cfg.idle{return None;}
                pending+=1;
                Message::Ping(Default::default())
            },
            next=from.next()=>{
                let msg=next?.ok()?;
                let size=match &msg{Message::Binary(bytes)=>bytes.len(),_=>0};if !rate.allow(size,2048,32*1024*1024){return None;}
                match msg{
                    Message::Binary(ref bytes) if !bytes.is_empty()=>{
                        *last_data.lock()=Instant::now();
                        g.metrics.bytes.fetch_add(bytes.len() as u64,Relaxed);
                        msg
                    }
                    Message::Pong(_)=>{pending=0;continue;}
                    Message::Ping(_)=>continue,
                    _=>return None,
                }
            }
        };
        let _pending = g.metrics.sending();
        timeout(g.cfg.write, to.send(frame)).await.ok()?.ok()?;
    }
}
