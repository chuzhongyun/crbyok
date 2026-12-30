//! Multiplexes `agent.v1.AgentHostService` RPCs over Cursor's accepted `ConnectTarget` stream.
use std::{
    collections::HashMap,
    io::Read,
    pin::Pin,
    sync::{
        atomic::{AtomicU64, Ordering},
        Arc,
    },
    time::Duration,
};

use bytes::{BufMut, Bytes, BytesMut};
use flate2::read::GzDecoder;
use futures_util::{Stream, StreamExt};
use parking_lot::Mutex;
use prost::Message;
use tokio::sync::{mpsc, watch};
use tokio_stream::wrappers::UnboundedReceiverStream;

use crate::{
    cursor::protocol::proto::aiserver::v1::remote_presence::{
        TunnelFrame, TunnelSettings, WindowUpdate, FRAME_KIND_ERROR, FRAME_KIND_REQUEST,
        FRAME_KIND_RESPONSE,
    },
    Error, Result,
};

const AGENT_HOST_SERVICE: &str = "/agent.v1.AgentHostService/";
const CANCEL_METHOD: &str = "/cursor.remote-agent-host/CancelRequest";
const TUNNEL_SETTINGS_METHOD: &str = "/cursor.remote-agent-host/TunnelSettings";
const WINDOW_UPDATE_METHOD: &str = "/cursor.remote-agent-host/WindowUpdate";
const INITIAL_WINDOW_BYTES: u32 = 16 * 1024 * 1024;
const INITIAL_WINDOW_FRAMES: u32 = 4096;
const UNARY_TIMEOUT: Duration = Duration::from_secs(20);
const MAX_FRAME_BYTES: usize = 64 * 1024 * 1024;
const FLAG_COMPRESSED: u8 = 0x01;
const FLAG_END_STREAM: u8 = 0x02;

type ResponseTx = mpsc::UnboundedSender<Result<Vec<u8>>>;
type ResponseRx = mpsc::UnboundedReceiver<Result<Vec<u8>>>;
type OpenedCall = (String, u64, ResponseRx);

struct PendingCall {
    tx: ResponseTx,
    is_stream: bool,
}

/// Manages the single active `ConnectTarget` bidirectional stream from Cursor.
#[derive(Clone)]
pub struct RemoteHostRpc {
    current: Arc<Mutex<Option<ActiveConnection>>>,
    next_connection_id: Arc<AtomicU64>,
    next_call_id: Arc<AtomicU64>,
    connected: watch::Sender<Option<u64>>,
}

struct ActiveConnection {
    id: u64,
    outgoing: mpsc::UnboundedSender<TunnelFrame>,
    pending: HashMap<String, PendingCall>,
}

impl Default for RemoteHostRpc {
    fn default() -> Self {
        let (connected, _) = watch::channel(None);
        Self {
            current: Arc::new(Mutex::new(None)),
            next_connection_id: Arc::new(AtomicU64::new(1)),
            next_call_id: Arc::new(AtomicU64::new(1)),
            connected,
        }
    }
}

impl RemoteHostRpc {
    pub fn is_connected(&self) -> bool {
        self.connected.borrow().is_some()
    }

    pub fn subscribe_connected(&self) -> watch::Receiver<Option<u64>> {
        self.connected.subscribe()
    }

    /// Accepts one `ConnectTarget` HTTP streaming body and returns the response body stream.
    pub fn accept(
        &self,
        incoming: impl Stream<Item = std::result::Result<Bytes, axum::Error>> + Send + Unpin + 'static,
    ) -> impl Stream<Item = std::result::Result<Bytes, std::convert::Infallible>> {
        let id = self.next_connection_id.fetch_add(1, Ordering::Relaxed);
        let (outgoing, frames) = mpsc::unbounded_channel();
        // Cursor's `nmt.serve` requires `TunnelSettings` as the very first frame
        // before marking the tunnel connected or accepting RPC requests.
        let _ = outgoing.send(TunnelFrame {
            id: String::new(),
            method: TUNNEL_SETTINGS_METHOD.to_owned(),
            data: TunnelSettings {
                protocol_revision: 1,
                initial_window_bytes: INITIAL_WINDOW_BYTES,
                initial_window_frames: INITIAL_WINDOW_FRAMES,
                pushes_controller_challenges_on_connect: true,
            }
            .encode_to_vec(),
            kind: FRAME_KIND_RESPONSE,
            error: String::new(),
        });
        *self.current.lock() = Some(ActiveConnection {
            id,
            outgoing,
            pending: HashMap::new(),
        });
        self.connected.send_replace(Some(id));

        let this = self.clone();
        tokio::spawn(async move {
            if let Err(error) = this.read_loop(id, incoming).await {
                tracing::warn!(connection_id = id, %error, "Cursor remote host connection ended");
            }
            this.drop_connection(Some(id));
        });

        UnboundedReceiverStream::new(frames)
            .map(|frame| Ok(encode_envelope(0, &frame.encode_to_vec())))
            .chain(futures_util::stream::once(async {
                Ok(encode_envelope(FLAG_END_STREAM, b"{}"))
            }))
    }

    pub async fn unary<Req, Res>(&self, method: &str, request: &Req) -> Result<Res>
    where
        Req: Message,
        Res: Message + Default,
    {
        let mut rx = self.open_call(method, request.encode_to_vec())?;
        let raw = tokio::time::timeout(UNARY_TIMEOUT, rx.recv())
            .await
            .map_err(|_| Error::Protocol(format!("Cursor remote RPC timed out: {method}")))?
            .ok_or_else(|| {
                Error::Protocol(format!("Cursor remote RPC closed early: {method}"))
            })??;
        Res::decode(raw.as_slice())
            .map_err(|error| Error::Protocol(format!("decode Cursor remote RPC {method}: {error}")))
    }

    pub fn server_stream<Req, Res>(
        &self,
        method: &str,
        request: &Req,
    ) -> Result<Pin<Box<dyn Stream<Item = Result<Res>> + Send>>>
    where
        Req: Message,
        Res: Message + Default + 'static,
    {
        let (call_id, conn_id, rx) =
            self.open_call_with_id(method, request.encode_to_vec(), true)?;
        let guard = StreamCancelGuard {
            rpc: self.clone(),
            conn_id,
            call_id,
        };
        let method_owned = method.to_owned();
        let stream = async_stream::stream! {
            let _guard = guard;
            let mut rx = rx;
            while let Some(item) = rx.recv().await {
                match item {
                    Ok(bytes) => match Res::decode(bytes.as_slice()) {
                        Ok(msg) => yield Ok(msg),
                        Err(error) => {
                            yield Err(Error::Protocol(format!(
                                "decode Cursor stream {method_owned}: {error}"
                            )));
                            break;
                        }
                    },
                    Err(error) => {
                        yield Err(error);
                        break;
                    }
                }
            }
        };
        Ok(Box::pin(stream))
    }

    fn open_call(&self, method: &str, data: Vec<u8>) -> Result<ResponseRx> {
        let (_, _, rx) = self.open_call_with_id(method, data, false)?;
        Ok(rx)
    }

    fn open_call_with_id(
        &self,
        method: &str,
        data: Vec<u8>,
        is_stream: bool,
    ) -> Result<OpenedCall> {
        let call_id = format!("cr-{}", self.next_call_id.fetch_add(1, Ordering::Relaxed));
        let full_method = if method.starts_with('/') {
            method.to_owned()
        } else {
            format!("{AGENT_HOST_SERVICE}{method}")
        };

        let mut guard = self.current.lock();
        let conn = guard
            .as_mut()
            .ok_or_else(|| Error::Protocol("Cursor remote host is not connected".into()))?;
        let (tx, rx) = mpsc::unbounded_channel();
        conn.pending
            .insert(call_id.clone(), PendingCall { tx, is_stream });
        let frame = TunnelFrame {
            id: call_id.clone(),
            method: full_method,
            data,
            kind: FRAME_KIND_REQUEST,
            error: String::new(),
        };
        if conn.outgoing.send(frame).is_err() {
            conn.pending.remove(&call_id);
            return Err(Error::Protocol("Cursor remote host stream closed".into()));
        }
        Ok((call_id, conn.id, rx))
    }

    fn cancel_call(&self, conn_id: u64, call_id: &str) {
        let mut guard = self.current.lock();
        let Some(conn) = guard.as_mut().filter(|c| c.id == conn_id) else {
            return;
        };
        conn.pending.remove(call_id);
        let _ = conn.outgoing.send(TunnelFrame {
            id: call_id.to_owned(),
            method: CANCEL_METHOD.to_owned(),
            data: Vec::new(),
            kind: FRAME_KIND_RESPONSE,
            error: String::new(),
        });
    }

    async fn read_loop(
        &self,
        id: u64,
        mut incoming: impl Stream<Item = std::result::Result<Bytes, axum::Error>> + Unpin,
    ) -> Result<()> {
        let mut buffer = BytesMut::new();
        while let Some(chunk) = incoming.next().await {
            let chunk = chunk
                .map_err(|error| Error::Protocol(format!("Cursor ConnectTarget read: {error}")))?;
            buffer.extend_from_slice(&chunk);
            while let Some((flags, payload)) = take_envelope(&mut buffer)? {
                if flags & FLAG_END_STREAM != 0 {
                    return Ok(());
                }
                let raw = decompress_if_needed(flags, payload)?;
                let frame = TunnelFrame::decode(raw.as_slice())
                    .map_err(|error| Error::Protocol(format!("decode TunnelFrame: {error}")))?;
                self.dispatch_incoming(id, frame);
            }
        }
        Ok(())
    }

    fn dispatch_incoming(&self, conn_id: u64, frame: TunnelFrame) {
        let mut guard = self.current.lock();
        let Some(conn) = guard.as_mut().filter(|c| c.id == conn_id) else {
            return;
        };
        match frame.kind {
            FRAME_KIND_REQUEST => {
                // Echo Cursor heartbeat/ping requests so the tunnel remains healthy.
                let _ = conn.outgoing.send(TunnelFrame {
                    id: frame.id,
                    method: frame.method,
                    data: Vec::new(),
                    kind: FRAME_KIND_RESPONSE,
                    error: String::new(),
                });
            }
            FRAME_KIND_RESPONSE => {
                let is_stream = conn.pending.get(&frame.id).map(|p| p.is_stream);
                match is_stream {
                    Some(true) => {
                        if frame.data.is_empty() {
                            // Cursor signals end-of-stream with an empty response frame.
                            conn.pending.remove(&frame.id);
                        } else {
                            let bytes_len = frame.data.len() as u32;
                            let send_failed = conn
                                .pending
                                .get(&frame.id)
                                .is_some_and(|p| p.tx.send(Ok(frame.data)).is_err());
                            if send_failed {
                                conn.pending.remove(&frame.id);
                            } else {
                                let _ = conn.outgoing.send(TunnelFrame {
                                    id: frame.id,
                                    method: WINDOW_UPDATE_METHOD.to_owned(),
                                    data: WindowUpdate {
                                        bytes: bytes_len,
                                        frames: 1,
                                    }
                                    .encode_to_vec(),
                                    kind: FRAME_KIND_RESPONSE,
                                    error: String::new(),
                                });
                            }
                        }
                    }
                    Some(false) => {
                        if let Some(pending) = conn.pending.remove(&frame.id) {
                            let _ = pending.tx.send(Ok(frame.data));
                        }
                    }
                    None => {}
                }
            }
            FRAME_KIND_ERROR => {
                if let Some(pending) = conn.pending.remove(&frame.id) {
                    let message = if frame.error.is_empty() {
                        format!("Cursor remote host error on {}", frame.method)
                    } else {
                        frame.error
                    };
                    let _ = pending.tx.send(Err(Error::Protocol(message)));
                }
            }
            _ => {}
        }
    }

    fn drop_connection(&self, id: Option<u64>) {
        let mut guard = self.current.lock();
        if id.is_none() || guard.as_ref().map(|c| c.id) == id {
            *guard = None;
            self.connected.send_replace(None);
        }
    }
}

struct StreamCancelGuard {
    rpc: RemoteHostRpc,
    conn_id: u64,
    call_id: String,
}

impl Drop for StreamCancelGuard {
    fn drop(&mut self) {
        self.rpc.cancel_call(self.conn_id, &self.call_id);
    }
}

fn encode_envelope(flags: u8, payload: &[u8]) -> Bytes {
    let mut out = BytesMut::with_capacity(5 + payload.len());
    out.put_u8(flags);
    out.put_u32(payload.len() as u32);
    out.extend_from_slice(payload);
    out.freeze()
}

fn take_envelope(buffer: &mut BytesMut) -> Result<Option<(u8, Bytes)>> {
    if buffer.len() < 5 {
        return Ok(None);
    }
    let flags = buffer[0];
    let len = u32::from_be_bytes([buffer[1], buffer[2], buffer[3], buffer[4]]) as usize;
    if len > MAX_FRAME_BYTES {
        return Err(Error::Protocol(format!(
            "Cursor ConnectTarget frame too large: {len} bytes"
        )));
    }
    if buffer.len() < 5 + len {
        return Ok(None);
    }
    let _ = buffer.split_to(5);
    let payload = buffer.split_to(len).freeze();
    Ok(Some((flags, payload)))
}

fn decompress_if_needed(flags: u8, payload: Bytes) -> Result<Vec<u8>> {
    if flags & FLAG_COMPRESSED == 0 {
        return Ok(payload.to_vec());
    }
    let mut decoder = GzDecoder::new(payload.as_ref());
    let mut out = Vec::new();
    decoder
        .read_to_end(&mut out)
        .map_err(|error| Error::Protocol(format!("decompress ConnectTarget frame: {error}")))?;
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::cursor::protocol::proto::agent::v1 as pb;

    #[tokio::test]
    async fn background_work_snapshot_and_cancel_use_session_stream() {
        let rpc = RemoteHostRpc::default();
        let (tx, rx) = mpsc::unbounded_channel::<std::result::Result<Bytes, axum::Error>>();
        let mut outgoing = Box::pin(rpc.accept(UnboundedReceiverStream::new(rx)));
        outgoing.next().await.unwrap().unwrap();
        let agent = crate::cursor::remote_host::CursorRemoteAdapter::new(rpc.clone());
        let mut stream = agent.watch_tasks("s1").unwrap();
        let decode = |bytes: Bytes| {
            let mut buf = BytesMut::from(bytes.as_ref());
            let (_, payload) = take_envelope(&mut buf).unwrap().unwrap();
            TunnelFrame::decode(payload.as_ref()).unwrap()
        };
        let request = decode(outgoing.next().await.unwrap().unwrap());
        assert!(request.method.ends_with("/WatchSessionBackgroundWork"));
        assert_eq!(
            pb::WatchAgentHostSessionBackgroundWorkRequest::decode(request.data.as_slice())
                .unwrap()
                .session_id,
            "s1"
        );
        let snapshot = pb::WatchAgentHostSessionBackgroundWorkEvent {
            event: Some(
                pb::watch_agent_host_session_background_work_event::Event::Snapshot(
                    pb::AgentHostSessionBackgroundWorkSnapshot {
                        work: vec![pb::AgentHostBackgroundWork {
                            id: "job".into(),
                            kind: 1,
                            has_abort: true,
                            ..Default::default()
                        }],
                    },
                ),
            ),
        };
        let response = TunnelFrame {
            data: snapshot.encode_to_vec(),
            kind: FRAME_KIND_RESPONSE,
            ..request
        };
        tx.send(Ok(encode_envelope(0, &response.encode_to_vec())))
            .unwrap();
        let tasks = stream.next().await.unwrap().unwrap();
        assert_eq!(tasks[0].id, "job");
        drop(stream);
        tokio::time::timeout(Duration::from_secs(2), async {
            loop {
                let cancel = decode(outgoing.next().await.unwrap().unwrap());
                if cancel.method == CANCEL_METHOD {
                    assert_eq!(cancel.id, response.id);
                    break;
                }
            }
        })
        .await
        .unwrap();
    }

    #[tokio::test]
    async fn cursor_catalog_edits_encode_the_displayed_session_and_reject_stale_values() {
        use serde_json::json;
        let rpc = RemoteHostRpc::default();
        let (tx, rx) = mpsc::unbounded_channel::<std::result::Result<Bytes, axum::Error>>();
        let mut outgoing = Box::pin(rpc.accept(UnboundedReceiverStream::new(rx)));
        outgoing.next().await.unwrap().unwrap();
        let agent = crate::cursor::remote_host::CursorRemoteAdapter::new(rpc.clone());
        let current: remote_protocol::LinkSessionSummary = serde_json::from_value(json!({
            "session_id":"S","title":"A","client":"cursor","state":"idle","updated_at_ms":1,
            "workspace_paths":[],"hydrated":true,"tasks":[],"pinned":false,"archived":false
        }))
        .unwrap();
        let stale = json!({"change":"title","previous":"B","value":"C"});
        assert!(agent.organize("S", &stale, &current).await.is_err());
        for (method, change) in [
            (
                "SetSessionTitle",
                json!({"change":"title","previous":"A","value":"New"}),
            ),
            (
                "SetSessionPinned",
                json!({"change":"pinned","previous":false,"value":true}),
            ),
            (
                "SetSessionArchived",
                json!({"change":"archived","previous":false,"value":true}),
            ),
        ] {
            let edit = agent.organize("S", &change, &current);
            let reply = async {
                let raw = outgoing.next().await.unwrap().unwrap();
                let mut buf = BytesMut::from(raw.as_ref());
                let (_, payload) = take_envelope(&mut buf).unwrap().unwrap();
                let frame = TunnelFrame::decode(payload.as_ref()).unwrap();
                assert_eq!(frame.method, format!("{AGENT_HOST_SERVICE}{method}"));
                // Protobuf field 1 is the exact session. Field 2 is the title or bool.
                assert_eq!(
                    frame.data,
                    if method == "SetSessionTitle" {
                        &b"\x0a\x01S\x12\x03New"[..]
                    } else {
                        &b"\x0a\x01S\x10\x01"[..]
                    }
                );
                let response = TunnelFrame {
                    data: vec![],
                    kind: FRAME_KIND_RESPONSE,
                    ..frame
                };
                tx.send(Ok(encode_envelope(0, &response.encode_to_vec())))
                    .unwrap();
            };
            let (result, ()) =
                tokio::time::timeout(Duration::from_secs(2), async { tokio::join!(edit, reply) })
                    .await
                    .unwrap();
            result.unwrap();
        }
    }

    #[tokio::test]
    async fn unary_rpc_and_heartbeat_echo_round_trip() {
        let rpc = RemoteHostRpc::default();
        let (in_tx, in_rx) = mpsc::unbounded_channel::<std::result::Result<Bytes, axum::Error>>();
        let mut outgoing = Box::pin(rpc.accept(UnboundedReceiverStream::new(in_rx)));

        assert!(rpc.is_connected());

        // 0. Server immediately emits initial TunnelSettings frame.
        let raw_settings = outgoing.next().await.unwrap().unwrap();
        let mut settings_buf = BytesMut::from(raw_settings.as_ref());
        let (settings_flags, settings_payload) = take_envelope(&mut settings_buf).unwrap().unwrap();
        assert_eq!(settings_flags, 0);
        let settings_frame = TunnelFrame::decode(settings_payload.as_ref()).unwrap();
        assert_eq!(settings_frame.method, TUNNEL_SETTINGS_METHOD);
        assert_eq!(settings_frame.kind, FRAME_KIND_RESPONSE);
        let settings = TunnelSettings::decode(settings_frame.data.as_slice()).unwrap();
        assert_eq!(settings.protocol_revision, 1);
        assert!(settings.initial_window_bytes > 0);
        assert!(settings.initial_window_frames > 0);

        // 1. Send a heartbeat REQUEST from simulated Cursor -> expect RESPONSE echo.
        let hb = TunnelFrame {
            id: "hb-1".into(),
            method: "/cursor.remote-agent-host/Heartbeat".into(),
            data: Vec::new(),
            kind: FRAME_KIND_REQUEST,
            error: String::new(),
        };
        in_tx
            .send(Ok(encode_envelope(0, &hb.encode_to_vec())))
            .unwrap();
        let raw_echo = outgoing.next().await.unwrap().unwrap();
        let mut buf = BytesMut::from(raw_echo.as_ref());
        let (flags, payload) = take_envelope(&mut buf).unwrap().unwrap();
        assert_eq!(flags, 0);
        let decoded = TunnelFrame::decode(payload.as_ref()).unwrap();
        assert_eq!(decoded.id, "hb-1");
        assert_eq!(decoded.kind, FRAME_KIND_RESPONSE);

        // 2. Call unary ListSessions from server -> Cursor replies with snapshot.
        let rpc_call = rpc.clone();
        let call_task = tokio::spawn(async move {
            rpc_call
                .unary::<pb::ListAgentHostSessionsRequest, pb::ListAgentHostSessionsResponse>(
                    "ListSessions",
                    &pb::ListAgentHostSessionsRequest::default(),
                )
                .await
        });

        let raw_req = outgoing.next().await.unwrap().unwrap();
        let mut req_buf = BytesMut::from(raw_req.as_ref());
        let (_, req_payload) = take_envelope(&mut req_buf).unwrap().unwrap();
        let req_frame = TunnelFrame::decode(req_payload.as_ref()).unwrap();
        assert_eq!(req_frame.method, "/agent.v1.AgentHostService/ListSessions");

        let reply = pb::ListAgentHostSessionsResponse {
            sessions: vec![pb::AgentHostSession {
                session_id: "sess-1".into(),
                status: pb::AgentHostSessionStatus::Idle as i32,
                last_event_id: 7,
                ..Default::default()
            }],
        };
        let res_frame = TunnelFrame {
            id: req_frame.id,
            method: req_frame.method,
            data: reply.encode_to_vec(),
            kind: FRAME_KIND_RESPONSE,
            error: String::new(),
        };
        in_tx
            .send(Ok(encode_envelope(0, &res_frame.encode_to_vec())))
            .unwrap();

        let response = call_task.await.unwrap().unwrap();
        assert_eq!(response.sessions.len(), 1);
        assert_eq!(response.sessions[0].session_id, "sess-1");
    }
}
