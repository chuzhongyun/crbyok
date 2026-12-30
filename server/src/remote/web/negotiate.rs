//! Control frames never enter the RPC decoder. The browser makes exactly one
//! selection. A lost acknowledgement invalidates both paths.
use super::{connection::Link, denied, frames::Frames, rtc, Context};
use crate::Result;
use remote_web_crypto::{Handshake, Transport};
use serde::{Deserialize, Serialize};
use tokio::time::{timeout, Duration, Instant};
use uuid::Uuid;

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Signal {
    v: u8,
    id: Uuid,
    attempt: Uuid,
    policy: i64,
    seq: u64,
    kind: String,
    value: String,
}
pub(super) struct Control {
    socket: Frames,
    noise: Transport,
    id: Uuid,
    attempt: Uuid,
    policy: i64,
    rx: u64,
    tx: u64,
}
impl Control {
    async fn send(&mut self, kind: &str, value: &str) -> Result<()> {
        self.tx += 1;
        let data = serde_json::to_vec(&Signal {
            v: 1,
            id: self.id,
            attempt: self.attempt,
            policy: self.policy,
            seq: self.tx,
            kind: kind.into(),
            value: value.into(),
        })?;
        self.socket
            .send(self.noise.write(&data).map_err(|_| denied())?)
            .await
    }
    async fn read(&mut self) -> Result<Signal> {
        let bytes = self.socket.receive().await?;
        let s: Signal = serde_json::from_slice(&self.noise.read(&bytes).map_err(|_| denied())?)?;
        self.rx += 1;
        if s.v != 1
            || s.id != self.id
            || s.attempt != self.attempt
            || s.policy != self.policy
            || s.seq != self.rx
            || s.value.len() > 32768
        {
            return Err(denied());
        }
        Ok(s)
    }
    async fn relay(mut self) -> Result<Selected> {
        self.send("selected", "relay").await?;
        Ok((self.socket, self.noise, None))
    }
    pub async fn watch(mut self) -> Result<()> {
        let mut previous = Instant::now();
        loop {
            let ping = timeout(Duration::from_secs(10), self.read())
                .await
                .map_err(|_| denied())??;
            if ping.kind != "alive"
                || !ping.value.is_empty()
                || previous.elapsed() > Duration::from_secs(10)
                || previous.elapsed() < Duration::from_secs(1)
            {
                return Err(denied());
            }
            previous = Instant::now();
            self.send("alive", "").await?;
        }
    }
}
type Selected = (Frames, Transport, Option<Control>);
pub(super) async fn handshake(
    socket: &mut Frames,
    ctx: &Context,
    link: &Link,
    prologue: &[u8],
) -> Result<Transport> {
    let mut h = Handshake::new(false, &ctx.identity.noise, prologue).map_err(|_| denied())?;
    h.read(&socket.receive().await?).map_err(|_| denied())?;
    socket.send(h.write(&[]).map_err(|_| denied())?).await?;
    h.read(&socket.receive().await?).map_err(|_| denied())?;
    h.finish(&link.peer.noise).map_err(|_| denied())
}
pub(super) async fn choose(
    ctx: &Context,
    link: &Link,
    socket: Frames,
    noise: Transport,
) -> Result<Selected> {
    let Some(attempt) = link.attempt else {
        return Ok((socket, noise, None));
    };
    let b = &ctx.binding;
    if !b.grant.direct {
        return Err(denied());
    }
    let mut c = Control {
        socket,
        noise,
        id: link.id,
        attempt,
        policy: b.version,
        rx: 0,
        tx: 0,
    };
    c.send("ready", "49168").await?;
    let request = c.read().await?;
    if request.kind == "select" && request.value == "relay" {
        return c.relay().await;
    }
    if request.kind != "offer" {
        return Err(denied());
    }
    let Ok((answer, peer)) = rtc::answer(&request.value).await else {
        c.send("abort", "unavailable").await?;
        let route = c.read().await?;
        if route.kind == "select" && route.value == "relay" {
            return c.relay().await;
        }
        return Err(denied());
    };
    c.send("answer", &answer).await?;
    let prologue = link
        .peer
        .data_prologue(
            &ctx.identity.device(b)?,
            link.id.as_bytes(),
            b.version as u64,
            attempt.as_bytes(),
            link.grant.unwrap_or_default().as_bytes(),
        )
        .ok_or_else(denied)?;
    let mut direct = Frames::Direct(peer);
    let mut ready = None;
    let route = tokio::select! {biased;
      route=c.read()=>route?,
      result=handshake(&mut direct,ctx,link,&prologue)=>{
          let mut transport=result?;
          direct.send(transport.write(b"ready").map_err(|_|denied())?).await?;
          ready=Some(transport);
          c.read().await?
      }
    };
    if route.kind != "select" {
        return Err(denied());
    }
    if route.value == "relay" {
        return c.relay().await;
    }
    if route.value != "direct" {
        return Err(denied());
    }
    let transport = ready.ok_or_else(denied)?;
    c.send("selected", "direct").await?;
    Ok((direct, transport, Some(c)))
}
