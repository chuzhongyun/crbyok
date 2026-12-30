//! One data-only ICE-lite endpoint per attempt. The browser initiates checks.
//! We never use addresses supplied by the browser as outbound candidates.
use super::denied;
use crate::Result;
use std::{
    net::IpAddr,
    time::{Duration, Instant},
};
use str0m::{
    change::SdpOffer,
    channel::ChannelConfig,
    net::{Protocol, Receive},
    Candidate, Event, IceConnectionState, Input, Output, Rtc, RtcConfig,
};
use tokio::{net::UdpSocket, sync::mpsc, task::JoinHandle, time::timeout};
const MAX: usize = 49168;
const LABEL: &str = "crbyok";
const PROTOCOL: &str = "noise-v1";
pub(super) struct Direct {
    task: JoinHandle<Result<()>>,
    input: mpsc::Receiver<Vec<u8>>,
    output: mpsc::Sender<Vec<u8>>,
}
impl Drop for Direct {
    fn drop(&mut self) {
        self.task.abort()
    }
}
impl Direct {
    pub async fn receive(&mut self) -> Result<Vec<u8>> {
        self.input.recv().await.ok_or_else(denied)
    }
    pub async fn send(&mut self, bytes: Vec<u8>) -> Result<()> {
        timeout(Duration::from_secs(5), self.output.send(bytes))
            .await
            .map_err(|_| denied())?
            .map_err(|_| denied())
    }
}
fn offer(text: &str) -> Result<SdpOffer> {
    let mut data = false;
    if !text.is_ascii() || text.len() > 32768 {
        return Err(denied());
    }
    for line in text.lines() {
        if line.starts_with("m=") {
            if data
                || !line.starts_with("m=application ")
                || !line.ends_with(" UDP/DTLS/SCTP webrtc-datachannel")
            {
                return Err(denied());
            }
            data = true;
        }
        if line.starts_with("a=candidate:")
            || line.starts_with("a=remote-candidates:")
            || line == "a=ice-lite"
            || line.len() > 2048
        {
            return Err(denied());
        }
        if let Some(n) = line.strip_prefix("a=max-message-size:") {
            let n = n.parse::<usize>().map_err(|_| denied())?;
            if n != 0 && n < MAX {
                return Err(denied());
            }
        }
    }
    if !data {
        return Err(denied());
    }
    SdpOffer::from_sdp_string(text).map_err(|_| denied())
}
pub(super) async fn answer(text: &str) -> Result<(String, Direct)> {
    let offer = offer(text)?;
    let interfaces = if_addrs::get_if_addrs().map_err(|_| denied())?;
    let mut ips=interfaces.into_iter().filter(|i|!i.is_loopback()&&!i.is_p2p()&&i.is_oper_up())
 .map(|i|i.ip()).filter(|ip|matches!(ip,IpAddr::V4(v) if !v.is_link_local()&&!v.is_unspecified()&&!v.is_multicast())).collect::<Vec<_>>();
    ips.sort_by_key(|ip| !matches!(ip,IpAddr::V4(v) if v.is_private()));
    let ip = ips.first().ok_or_else(denied)?;
    let socket = UdpSocket::bind((*ip, 0)).await.map_err(|_| denied())?;
    let addr = socket.local_addr().map_err(|_| denied())?;
    let mut rtc = RtcConfig::new()
        .set_crypto_provider(str0m::crypto::from_feature_flags().into())
        .set_ice_lite(true)
        .set_sctp_max_buffered_amount(MAX * 8)
        .set_sctp_max_message_size(MAX as u32)
        .build(Instant::now());
    rtc.add_local_candidate(Candidate::host(addr, "udp").map_err(|_| denied())?);
    let answer = rtc
        .sdp_api()
        .accept_offer(offer)
        .map_err(|_| denied())?
        .to_sdp_string();
    let (tx, input) = mpsc::channel(8);
    let (output, rx) = mpsc::channel(4);
    let task = tokio::spawn(run(rtc, socket, tx, rx));
    Ok((
        answer,
        Direct {
            task,
            input,
            output,
        },
    ))
}
async fn run(
    mut rtc: Rtc,
    socket: UdpSocket,
    tx: mpsc::Sender<Vec<u8>>,
    mut rx: mpsc::Receiver<Vec<u8>>,
) -> Result<()> {
    let mut id = None;
    let mut pending: Option<Vec<u8>> = None;
    let mut buf = [0u8; 4096];
    let addr = socket.local_addr().map_err(|_| denied())?;
    let mut progress = Instant::now();
    loop {
        match rtc.poll_output().map_err(|_| denied())? {
            Output::Transmit(v) => {
                socket
                    .send_to(&v.contents, v.destination)
                    .await
                    .map_err(|_| denied())?;
            }
            Output::Event(Event::ChannelOpen(key, label)) => {
                let expected = ChannelConfig {
                    label: LABEL.into(),
                    protocol: PROTOCOL.into(),
                    ..Default::default()
                };
                if id.is_some()
                    || label != LABEL
                    || rtc.channel(key).and_then(|v| v.config().cloned()) != Some(expected)
                {
                    return Err(denied());
                }
                id = Some(key);
            }
            Output::Event(Event::ChannelData(d)) => {
                if !d.binary || id != Some(d.id) || d.data.is_empty() || d.data.len() > MAX {
                    return Err(denied());
                }
                // A burst of SCTP messages can outpace decryption. Keep the queue
                // bounded and let SCTP apply backpressure instead of dropping a
                // valid ordered stream as soon as the eighth slot fills.
                timeout(Duration::from_secs(1), tx.send(d.data))
                    .await
                    .map_err(|_| denied())?
                    .map_err(|_| denied())?;
            }
            Output::Event(
                Event::ChannelClose(_)
                | Event::IceConnectionStateChange(IceConnectionState::Disconnected),
            ) => return Err(denied()),
            Output::Timeout(deadline) => {
                if let (Some(key), Some(bytes)) = (id, pending.as_ref()) {
                    if rtc
                        .channel(key)
                        .ok_or_else(denied)?
                        .write(true, bytes)
                        .map_err(|_| denied())?
                    {
                        pending = None;
                        continue;
                    }
                    if progress.elapsed() >= Duration::from_secs(5) {
                        return Err(denied());
                    }
                }
                let input = tokio::select! {
                 _=tx.closed()=>return Ok(()),
                 data=rx.recv(),if id.is_some()&&pending.is_none()=>{pending=Some(data.ok_or_else(denied)?);progress=Instant::now();continue}
                 _=tokio::time::sleep_until(deadline.into())=>Input::Timeout(Instant::now()),
                 result=socket.recv_from(&mut buf)=>{
                   let(n,source)=result.map_err(|_|denied())?;
                   let Ok(contents)=(&buf[..n]).try_into()else{continue};
                   Input::Receive(Instant::now(),Receive{proto:Protocol::Udp,source,destination:addr,contents})
                 }
                };
                rtc.handle_input(input).map_err(|_| denied())?
            }
            _ => (),
        }
    }
}
