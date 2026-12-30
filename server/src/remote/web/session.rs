use super::{denied, frames::Frames};
use crate::{
    remote::{
        access::Access,
        dispatch::{Channel, Controller, Dispatcher},
    },
    storage::WebBinding,
    Result,
};
use remote_protocol::{is_bulk_method, RpcMessage};
use remote_web_crypto::Transport;
use std::collections::HashMap;
use tokio::{
    task::JoinSet,
    time::{Duration, Instant},
};
use tokio_util::sync::CancellationToken;

// The encrypted endpoint envelope is three big-endian u32 words followed
// by a UTF-8 JSON fragment. Identifiers never cross connection boundaries.
const SIZE: usize = 48 * 1024 - 12;
const LIMIT: usize = 16 * 1024 * 1024;
const TTL: Duration = Duration::from_secs(30);
#[derive(Default)]
struct Incoming(HashMap<u32, (u32, u32, Vec<u8>, Instant)>);
impl Incoming {
    fn push(&mut self, b: &[u8]) -> Result<Option<RpcMessage>> {
        if b.len() <= 12 || b.len() > SIZE + 12 {
            return Err(denied());
        }
        let word = |n: usize| u32::from_be_bytes(b[n..n + 4].try_into().expect("header checked"));
        let (id, i, total) = (word(0), word(4), word(8));
        if id == 0
            || total as usize > LIMIT.div_ceil(SIZE)
            || i >= total
            || (i + 1 < total && b.len() != SIZE + 12)
        {
            return Err(denied());
        }
        if i == 0 && self.0.len() >= 3 {
            return Err(denied());
        }
        let part = self
            .0
            .entry(id)
            .or_insert_with(|| (0, total, vec![], Instant::now()));
        if part.0 != i
            || part.1 != total
            || part.2.len() + b.len() - 12 > LIMIT
            || part.3.elapsed() > TTL
        {
            return Err(denied());
        }
        part.2.extend_from_slice(&b[12..]);
        part.0 += 1;
        if i + 1 < total {
            return Ok(None);
        }
        let (_, _, bytes, _) = self.0.remove(&id).ok_or_else(denied)?;
        Ok(Some(serde_json::from_slice(&bytes)?))
    }
}
struct Active(Channel);
impl Drop for Active {
    fn drop(&mut self) {
        self.0.close();
    }
}
struct Outgoing {
    id: u32,
    bytes: Vec<u8>,
    index: usize,
}
impl Outgoing {
    async fn write(&mut self, s: &mut Frames, t: &mut Transport) -> Result<bool> {
        let total = self.bytes.len().div_ceil(SIZE);
        let mut bytes = Vec::with_capacity(48 * 1024);
        for word in [self.id, self.index as u32, total as u32] {
            bytes.extend(word.to_be_bytes());
        }
        bytes.extend_from_slice(
            &self.bytes[self.index * SIZE..self.bytes.len().min((self.index + 1) * SIZE)],
        );
        s.send(t.write(&bytes).map_err(|_| denied())?).await?;
        self.index += 1;
        Ok(self.index == total)
    }
}
pub(super) struct AccessInfo<'a> {
    pub owner: String,
    pub name: String,
    pub binding: &'a WebBinding,
}
pub(super) async fn run(
    dispatch: &Dispatcher,
    d: AccessInfo<'_>,
    stop: CancellationToken,
    s: &mut Frames,
    noise: &mut Transport,
) -> Result<()> {
    let (channel, mut events) = dispatch.channel(
        Controller::Web(d.owner, d.binding.version as u64),
        d.name.clone(),
        Access::Web(d.binding.grant.clone()),
        stop.clone(),
    );
    let _active = Active(channel.clone());
    let _push = channel.push_loop();
    let mut jobs = JoinSet::new();
    let mut incoming = Incoming::default();
    let mut outgoing: Option<Outgoing> = None;
    let mut serial = 0;
    let mut seq = 0u64;
    let mut next_id = 0u32;
    let mut tick = tokio::time::interval(Duration::from_secs(1));
    loop {
        tokio::select! {
            biased;
            _=stop.cancelled()=>return Ok(()),
            _=tick.tick()=>{
                if incoming.0.values().any(|p|p.3.elapsed()>=TTL){return Err(denied());}
            }
            result=jobs.join_next(),if !jobs.is_empty()=>if !matches!(result,Some(Ok(true))){return Err(denied());},
            bytes=s.receive()=>{
                let plain=noise.read(&bytes?).map_err(|_|denied())?;

                let Some(request)=incoming.push(&plain)? else {continue};
                let RpcMessage::Request{id,m,p}=request else{return Err(denied());};
                if id==0||id>9_007_199_254_740_991||jobs.len()>=4{return Err(denied());}
                if is_bulk_method(&m){
                    let c=channel.clone();
                    jobs.spawn(async move{c.enqueue(id,&m,p).await});
                }else if !channel.enqueue(id,&m,p).await{return Err(denied());}
            }
            msg=events.recv(),if outgoing.is_none()=>{
                let mut msg=msg.ok_or_else(denied)?;
                if !channel.push_allowed(&msg){continue;}
                if let RpcMessage::Event{ev,d}= &mut msg{
                    if ev=="session"{
                        let current=d["serial"].as_u64().ok_or_else(denied)?;
                        if serial!=current{serial=current;seq=0;}
                        seq+=1;
                        d["seq"]=seq.into();
                    }
                }
                let bytes=serde_json::to_vec(&msg)?;
                if bytes.len()>LIMIT{return Err(denied());}
                next_id=next_id.checked_add(1).ok_or_else(denied)?;
                outgoing=Some(Outgoing{id:next_id,bytes,index:0});
            }
            _=std::future::ready(()),if outgoing.is_some()=>{
                let item=outgoing.as_mut().ok_or_else(denied)?;
                tokio::select!{biased;
                    _=stop.cancelled()=>return Ok(()),
                    sent=item.write(s,noise)=>if sent?{outgoing=None;}
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn reject_invalid_or_reordered_parts_before_rpc() {
        let mut incoming = Incoming::default();
        let frame = |index: u32, total: u32| {
            [
                &1u32.to_be_bytes()[..],
                &index.to_be_bytes(),
                &total.to_be_bytes(),
                br#"{"id":1,"m":"state"}"#,
            ]
            .concat()
        };
        assert!(incoming.push(&frame(0, 0)).is_err());
        assert!(incoming.push(&frame(1, 2)).is_err());
        assert!(incoming.push(&frame(0, u32::MAX)).is_err());
        let mut incoming = Incoming::default();
        assert!(matches!(
            incoming.push(&frame(0, 1)).unwrap(),
            Some(RpcMessage::Request { id: 1, .. })
        ));
    }
}
