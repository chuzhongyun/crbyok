//! Mobile iroh E2EE client: handles pairing with 4×3 safety code verification,
//! live control stream JSON-RPC, incremental `SessionMirrorClient`, and bulk file/diff streams.
use std::{
    collections::HashMap,
    sync::{
        atomic::{AtomicU64, Ordering},
        Arc,
    },
    time::{SystemTime, UNIX_EPOCH},
};

use parking_lot::Mutex;
use remote_link::{
    compute_safety_code, identity::parse_public_key_b64url, identity::parse_public_key_hex,
    read_frame, write_frame, ConnectionMetrics, DeviceIdentity, LinkConnection, LinkNode,
    LinkNodeConfig, PairingPayload, RelayModeConfig, LINK_PROTOCOL_VERSION,
};
use remote_protocol::{
    LinkDeviceInfo, LinkFileEntry, LinkGitDiff, LinkSkill, LinkStateSnapshot, RpcMessage,
};
use serde::Serialize;
use serde_json::{json, Value};
use tauri::Emitter;
use tokio::sync::{mpsc, oneshot, Mutex as AsyncMutex};
use tokio_util::sync::CancellationToken;

use crate::store::{MobileStore, OfflineComputerCache, PairedComputer};
use crate::subscription::Subscription;
use std::time::Duration;

#[derive(Clone, Debug, Serialize)]
pub struct PendingPairingSession {
    pub desktop_device_id: String,
    pub desktop_name: String,
    pub safety_code: String,
    pub approval_required: bool,
}

#[derive(Clone, Debug, Serialize)]
pub struct ActiveConnectionStatus {
    pub connection_id: u64,
    pub connected: bool,
    pub device_id: Option<String>,
    pub name: Option<String>,
    pub metrics: Option<ConnectionMetrics>,
    pub state: Option<LinkStateSnapshot>,
}

struct Waiting {
    reply: oneshot::Sender<Result<Value, String>>,
    method: String,
    sid: String,
    serial: u64,
}
type PendingRequests = Arc<Mutex<HashMap<u64, Waiting>>>;

struct PendingConfirm {
    confirm_tx: oneshot::Sender<bool>,
    result_rx: oneshot::Receiver<Result<PairedComputer, String>>,
}

struct LiveSession {
    connection_id: u64,
    computer: PairedComputer,
    conn: LinkConnection,
    tx: mpsc::UnboundedSender<RpcMessage>,
    pending: PendingRequests,
    subscription: Arc<Mutex<Subscription>>,
    state: Arc<Mutex<Option<LinkStateSnapshot>>>,
    stop: CancellationToken,
}

#[derive(Clone)]
pub struct MobileLinkClient {
    store: MobileStore,
    identity: DeviceIdentity,
    app: Option<tauri::AppHandle>,
    node: Arc<AsyncMutex<Option<LinkNode>>>,
    next_id: Arc<AtomicU64>,
    live: Arc<AsyncMutex<Option<LiveSession>>>,
    connecting: Arc<AsyncMutex<()>>,
    pending_confirm: Arc<AsyncMutex<Option<PendingConfirm>>>,
}

impl MobileLinkClient {
    pub fn new(store: MobileStore, app: Option<tauri::AppHandle>) -> Result<Self, String> {
        let identity = store.load_or_create_identity()?;
        Ok(Self {
            store,
            identity,
            app,
            node: Arc::new(AsyncMutex::new(None)),
            next_id: Arc::new(AtomicU64::new(1)),
            live: Arc::new(AsyncMutex::new(None)),
            connecting: Default::default(),
            pending_confirm: Arc::new(AsyncMutex::new(None)),
        })
    }

    pub fn load_offline_cache(&self, device_id: &str) -> OfflineComputerCache {
        self.store.load_offline_cache(device_id)
    }

    pub fn device_id(&self) -> String {
        self.identity.device_id()
    }

    pub fn fingerprint(&self) -> String {
        self.identity.fingerprint()
    }

    pub fn list_computers(&self) -> Vec<PairedComputer> {
        self.store.list_computers()
    }

    pub fn configure_cache(&self, enabled: bool) -> Result<(), String> {
        self.store.configure_cache(enabled)
    }
    pub fn cache_enabled(&self) -> bool {
        self.store.cache_enabled()
    }

    pub async fn remove_computer(&self, device_id: &str, revoke: bool) -> Result<(), String> {
        let _lock = self.connecting.lock().await;
        if revoke {
            let status = self.connection_status().await;
            if !status.connected || status.device_id.as_deref() != Some(device_id) {
                return Err("Computer disconnected".into());
            }
            self.request_on(Some(status.connection_id), "unpair", json!({}))
                .await?;
        }
        self.disconnect_if(device_id).await;
        self.store.remove_computer(device_id)
    }

    async fn ensure_node(&self, direct: bool) -> Result<LinkNode, String> {
        let mut guard = self.node.lock().await;
        if let Some(node) = guard.as_ref().filter(|n| n.direct_only() == direct) {
            return Ok(node.clone());
        }
        if let Some(node) = guard.take() {
            node.close().await;
        }
        let node = LinkNode::bind(LinkNodeConfig {
            identity: self.identity.clone(),
            relay_mode: if direct {
                RelayModeConfig::DirectOnly {
                    udp_port: 0,
                    public_address: None,
                }
            } else {
                RelayModeConfig::Auto
            },
            preferred_udp_port: None,
        })
        .await
        .map_err(|e| format!("bind mobile iroh node: {e}"))?;
        *guard = Some(node.clone());
        Ok(node)
    }

    /// Starts pairing from a scanned/pasted `crbyok://pair?...` URI or nearby LAN discovery.
    pub async fn begin_pairing(
        &self,
        uri: Option<String>,
        nearby_pubkey_b64url: Option<String>,
        nearby_addrs: Vec<String>,
        phone_name: String,
    ) -> Result<PendingPairingSession, String> {
        let (desktop_pubkey, relays, addrs, token, is_nearby, direct) = if let Some(uri) = uri {
            let payload = PairingPayload::from_uri(&uri).map_err(|e| e.to_string())?;
            let pk = payload.desktop_public_key().map_err(|e| e.to_string())?;
            (
                pk,
                payload.r,
                payload.a,
                Some(payload.t),
                false,
                payload.direct_only,
            )
        } else if let Some(pk_b64) = nearby_pubkey_b64url {
            let pk = parse_public_key_b64url(&pk_b64).map_err(|e| e.to_string())?;
            (pk, Vec::new(), nearby_addrs, None, true, true)
        } else {
            return Err("Either pairing URI or nearby desktop key is required".into());
        };

        let node = self.ensure_node(direct).await?;
        let conn = node
            .connect(desktop_pubkey, &relays, &addrs)
            .await
            .map_err(|e| format!("connect desktop for pairing: {e}"))?;
        let (mut send, mut recv) = conn
            .open_bi()
            .await
            .map_err(|e| format!("open pairing control stream: {e}"))?;

        let hello_id = self.next_id.fetch_add(1, Ordering::Relaxed);
        let platform = mobile_platform();
        let mut params = json!({
            "version":LINK_PROTOCOL_VERSION,"name": phone_name,
            "platform": platform,
        });
        if let Some(tok) = token {
            params["token"] = Value::String(tok);
        } else if is_nearby {
            params["request"] = Value::Bool(true);
        }
        let hello_bytes = serde_json::to_vec(&RpcMessage::Request {
            id: hello_id,
            m: "hello".into(),
            p: params,
        })
        .map_err(|e| e.to_string())?;
        write_frame(&mut send, &hello_bytes)
            .await
            .map_err(|e| e.to_string())?;

        let raw = tokio::time::timeout(Duration::from_secs(15), read_frame(&mut recv))
            .await
            .map_err(|_| "hello timeout")?
            .map_err(|e| e.to_string())?
            .ok_or_else(|| "desktop closed connection during hello".to_owned())?;
        let reply: RpcMessage = serde_json::from_slice(&raw).map_err(|e| e.to_string())?;
        let result_val = match reply {
            RpcMessage::Response { r: Some(v), .. } => v,
            RpcMessage::Response { e: Some(err), .. } => {
                return Err(format!("{}: {}", err.code, err.message));
            }
            _ => return Err("unexpected hello response".into()),
        };

        let device_info: LinkDeviceInfo =
            serde_json::from_value(result_val.get("device").cloned().unwrap_or(Value::Null))
                .map_err(|e| format!("invalid desktop device info: {e}"))?;
        if device_info.device_id != conn.remote_device_id() {
            return Err("desktop identity mismatch".into());
        }
        if device_info.protocol_version != LINK_PROTOCOL_VERSION {
            return Err("version: Update desktop and mobile".into());
        }
        if result_val["pairing"] != true {
            return Err("Start a new pairing on the desktop".into());
        }
        let approval_required = result_val
            .get("approval")
            .and_then(Value::as_bool)
            .unwrap_or(false);

        let safety_code =
            compute_safety_code(desktop_pubkey.as_bytes(), &self.identity.public_bytes());
        let pending = PendingPairingSession {
            desktop_device_id: device_info.device_id.clone(),
            desktop_name: device_info.name.clone(),
            safety_code,
            approval_required,
        };

        let (confirm_tx, confirm_rx) = oneshot::channel::<bool>();
        let (result_tx, result_rx) = oneshot::channel::<Result<PairedComputer, String>>();
        let store = self.store.clone();
        let confirm_id = self.next_id.fetch_add(1, Ordering::Relaxed);
        let fallback_relays = relays;
        let fallback_addrs = addrs;

        tokio::spawn(async move {
            let accepted = confirm_rx.await.unwrap_or(false);
            if !accepted {
                conn.close(0, b"cancelled");
                let _ = result_tx.send(Err("Pairing cancelled".into()));
                return;
            }
            let bytes = match serde_json::to_vec(&RpcMessage::Request {
                id: confirm_id,
                m: "confirm".into(),
                p: json!({}),
            }) {
                Ok(b) => b,
                Err(e) => {
                    let _ = result_tx.send(Err(e.to_string()));
                    return;
                }
            };
            if let Err(e) = write_frame(&mut send, &bytes).await {
                let _ = result_tx.send(Err(e.to_string()));
                return;
            }
            match tokio::time::timeout(Duration::from_secs(90), read_frame(&mut recv))
                .await
                .unwrap_or(Ok(None))
            {
                Ok(Some(raw)) => match serde_json::from_slice::<RpcMessage>(&raw) {
                    Ok(RpcMessage::Response {
                        id,
                        r: Some(ref reply),
                        ..
                    }) if id == confirm_id && reply["paired"] == true => {
                        let computer = PairedComputer {
                            device_id: device_info.device_id,
                            name: device_info.name,
                            direct_only: device_info.direct_only,
                            relays: if device_info.relays.is_empty() {
                                fallback_relays
                            } else {
                                device_info.relays
                            },
                            addrs: if device_info.addrs.is_empty() {
                                fallback_addrs
                            } else {
                                device_info.addrs
                            },
                            paired_at_ms: now_ms(),
                            last_connected_ms: Some(now_ms()),
                        };
                        let res = store.upsert_computer(computer.clone()).map(|()| computer);
                        conn.close(0, b"paired");
                        let _ = result_tx.send(res);
                    }
                    Ok(RpcMessage::Response { e: Some(err), .. }) => {
                        conn.close(0, b"rejected");
                        let _ = result_tx.send(Err(format!("{}: {}", err.code, err.message)));
                    }
                    _ => {
                        conn.close(0, b"protocol");
                        let _ = result_tx.send(Err("unexpected confirm response".into()));
                    }
                },
                Ok(None) => {
                    let _ = result_tx.send(Err("desktop closed connection during confirm".into()));
                }
                Err(e) => {
                    let _ = result_tx.send(Err(e.to_string()));
                }
            }
        });

        *self.pending_confirm.lock().await = Some(PendingConfirm {
            confirm_tx,
            result_rx,
        });
        Ok(pending)
    }

    pub async fn finish_pairing(&self, accept: bool) -> Result<PairedComputer, String> {
        let pending = self
            .pending_confirm
            .lock()
            .await
            .take()
            .ok_or_else(|| "no pairing in progress".to_owned())?;
        let _ = pending.confirm_tx.send(accept);
        pending
            .result_rx
            .await
            .map_err(|_| "pairing task cancelled".to_owned())?
    }

    pub async fn connect_computer(
        &self,
        device_id: &str,
        phone_name: String,
        extra_addrs: Vec<String>,
    ) -> Result<ActiveConnectionStatus, String> {
        let _lock = self.connecting.lock().await;
        let connection_id = self.next_id.fetch_add(1, Ordering::Relaxed);
        let computer = self
            .store
            .list_computers()
            .into_iter()
            .find(|c| c.device_id == device_id)
            .ok_or_else(|| format!("paired computer not found: {device_id}"))?;
        self.disconnect_all().await;

        let pubkey = parse_public_key_hex(&computer.device_id).map_err(|e| e.to_string())?;
        let node = self.ensure_node(computer.direct_only).await?;
        let relays = if computer.direct_only {
            Vec::new()
        } else {
            computer.relays.clone()
        };
        let mut addrs = extra_addrs;
        for addr in &computer.addrs {
            if !addrs.contains(addr) {
                addrs.push(addr.clone());
            }
        }
        let conn = node
            .connect(pubkey, &relays, &addrs)
            .await
            .map_err(|e| format!("connect desktop: {e}"))?;
        let (mut send, mut recv) = conn
            .open_bi()
            .await
            .map_err(|e| format!("open control stream: {e}"))?;

        let hello_id = self.next_id.fetch_add(1, Ordering::Relaxed);
        let hello_bytes = serde_json::to_vec(&RpcMessage::Request {
            id: hello_id,
            m: "hello".into(),
            p: json!({ "version":LINK_PROTOCOL_VERSION,"name": phone_name, "platform": mobile_platform() }),
        })
        .map_err(|e| e.to_string())?;
        write_frame(&mut send, &hello_bytes)
            .await
            .map_err(|e| e.to_string())?;
        let raw = tokio::time::timeout(Duration::from_secs(15), read_frame(&mut recv))
            .await
            .map_err(|_| "hello timeout")?
            .map_err(|e| e.to_string())?
            .ok_or_else(|| "desktop closed connection".to_owned())?;
        let reply: RpcMessage = serde_json::from_slice(&raw).map_err(|e| e.to_string())?;
        let device_info: LinkDeviceInfo = match reply {
            RpcMessage::Response { r: Some(v), .. } => {
                serde_json::from_value(v.get("device").cloned().unwrap_or(Value::Null))
                    .map_err(|e| e.to_string())?
            }
            RpcMessage::Response { e: Some(err), .. } => {
                return Err(format!("{}: {}", err.code, err.message));
            }
            _ => return Err("unexpected hello response".into()),
        };

        if device_info.device_id != conn.remote_device_id() {
            return Err("desktop identity mismatch".into());
        }
        if device_info.protocol_version != LINK_PROTOCOL_VERSION {
            return Err("version: Update desktop and mobile".into());
        }
        // Refresh saved connection hints from desktop's hello reply.
        let updated = PairedComputer {
            device_id: computer.device_id.clone(),
            name: device_info.name.clone(),
            direct_only: device_info.direct_only,
            relays: device_info.relays,
            addrs: device_info.addrs,
            paired_at_ms: computer.paired_at_ms,
            last_connected_ms: Some(now_ms()),
        };
        let _ = self.store.upsert_computer(updated.clone());

        let (tx, mut rx) = mpsc::unbounded_channel::<RpcMessage>();
        let pending: PendingRequests = Arc::new(Mutex::new(HashMap::new()));
        let subscription = Arc::new(Mutex::new(Subscription::default()));
        let state: Arc<Mutex<Option<LinkStateSnapshot>>> = Arc::new(Mutex::new(None));
        let stop = CancellationToken::new();

        // Writer loop
        let w_stop = stop.clone();
        tokio::spawn(async move {
            loop {
                tokio::select! {
                    _ = w_stop.cancelled() => break,
                    msg = rx.recv() => {
                        let Some(msg) = msg else { break };
                        let Ok(bytes) = serde_json::to_vec(&msg) else { continue };
                        if write_frame(&mut send, &bytes).await.is_err() {
                            w_stop.cancel();break;
                        }
                    }
                }
            }
        });

        // Reader loop
        let r_stop = stop.clone();
        let r_pending = pending.clone();
        let sub = subscription.clone();
        let r_state = state.clone();
        let r_app = self.app.clone();
        let r_store = self.store.clone();
        let r_device_id = updated.device_id.clone();
        let r_conn = conn.clone();
        let r_name = updated.name.clone();
        let mut last_waiting = false;
        tokio::spawn(async move {
            loop {
                tokio::select! {
                    _ = r_stop.cancelled() => break,
                    frame = read_frame(&mut recv) => {
                        let Ok(Some(raw)) = frame else {
                            r_stop.cancel();
                            break;
                        };
                        let Ok(msg) = serde_json::from_slice::<RpcMessage>(&raw) else { continue };
                        match msg {
                            RpcMessage::Response { id, r, e } => {
                                let waiter=r_pending.lock().remove(&id);
                                if let Some(waiter)=waiter {
                                    let outcome = match (r, e) {
                                        (Some(val), _) => Ok(val),
                                        (_, Some(err)) => Err(format!("{}: {}", err.code, err.message)),
                                        _ => Ok(Value::Null),
                                    };
                                    let result=outcome.and_then(|value|{
                                        let mut view=match waiter.method.as_str(){
                                            "open"=>sub.lock().open(&waiter.sid,waiter.serial,value)?,
                                            "earlier"=>sub.lock().earlier(&waiter.sid,waiter.serial,value)?,
                                            "close"=>{sub.lock().close(&waiter.sid,waiter.serial);return Ok(value)},
                                            _=>return Ok(value),
                                        };
                                        view["connection_id"]=json!(connection_id);
                                        view["synced_ms"]=json!(now_ms());
                                        if view["hydrated"]==true {
                                            r_store.save_cached_session(&r_device_id,&waiter.sid,view.clone());
                                        }
                                        Ok(view)
                                    });
                                    let _ = waiter.reply.send(result);
                                }
                            }
                            RpcMessage::Event { ev, d } => match ev.as_str() {
                                "state" => {
                                    if let Ok(snap) = serde_json::from_value::<LinkStateSnapshot>(d) {
                                        *r_state.lock() = Some(snap.clone());
                                        r_store.save_cached_state(&r_device_id, &snap);
                                        if let Some(app) = r_app.as_ref() {
                                            let _ = app.emit("remote://status", ActiveConnectionStatus {connection_id,
                                                connected: true,
                                                device_id: Some(r_device_id.clone()),
                                                name: Some(r_name.clone()),
                                                metrics: Some(r_conn.metrics()),
                                                state: Some(snap),
                                            });
                                        }
                                    }
                                }
                                "output" => {
                                    if let (Some(sid),Some(serial),Some(app))=(d["session"].as_str(),d["serial"].as_u64(),r_app.as_ref()){
                                        if sub.lock().ready(sid,serial){
                                            let mut output=d;
                                            output["connection_id"]=json!(connection_id);
                                            let _=app.emit("remote://output",output);
                                        }
                                    }
                                }
                                "session" => {
                                    let result=sub.lock().push(d);
                                    match result {
                                        Ok(Some(mut view))=>{
                                            view["connection_id"]=json!(connection_id);
                                            view["synced_ms"]=json!(now_ms());
                                            if view["hydrated"]==true && (view["state"]!="running" || view["pending_interactions"].as_array().is_some_and(|i|i.is_empty()) && last_waiting) {
                                                if let Some(id)=view["session_id"].as_str(){r_store.save_cached_session(&r_device_id,id,view.clone());}
                                            }
                                            last_waiting=view["state"]=="awaiting_input";
                                            if let Some(app)=r_app.as_ref(){let _=app.emit("remote://session",view);}
                                        }
                                        Err(serial)=>if let Some(app)=r_app.as_ref(){let _=app.emit("remote://resync",serial);},
                                        _=>{}
                                    }
                                }
                                "unpaired" => {
                                    let _=r_store.remove_computer(&r_device_id);
                                    r_stop.cancel();
                                    break;
                                }
                                _ => {}
                            },
                            RpcMessage::Request { .. } => {}
                        }
                    }
                }
            }
            r_stop.cancel();
            r_pending.lock().clear();
            if let Some(app) = r_app.as_ref() {
                let _ = app.emit(
                    "remote://disconnected",
                    json!({ "device_id": r_device_id,"connection_id":connection_id }),
                );
            }
        });

        *self.live.lock().await = Some(LiveSession {
            computer: updated.clone(),
            conn,
            tx,
            pending,
            subscription,
            connection_id,
            state,
            stop,
        });

        // Fetch initial state snapshot immediately.
        let initial = self
            .request_on(Some(connection_id), "state", json!({}))
            .await;
        if let Err(err) = initial {
            self.disconnect_all().await;
            return Err(err);
        }
        let snap = match serde_json::from_value::<LinkStateSnapshot>(initial?) {
            Ok(snap) => snap,
            Err(error) => {
                self.disconnect_all().await;
                return Err(format!("invalid initial session list: {error}"));
            }
        };
        if let Some(live) = self
            .live
            .lock()
            .await
            .as_ref()
            .filter(|l| l.connection_id == connection_id)
        {
            let mut state = live.state.lock();
            if state.is_none() {
                self.store.save_cached_state(&updated.device_id, &snap);
                *state = Some(snap);
            }
        }
        let status = self.connection_status().await;
        if !status.connected || status.connection_id != connection_id {
            return Err("desktop disconnected during synchronization".into());
        }
        if let Some(app) = self.app.as_ref() {
            let _ = app.emit("remote://status", &status);
        }
        Ok(status)
    }

    pub async fn disconnect_all(&self) {
        if let Some(live) = self.live.lock().await.take() {
            live.stop.cancel();
            live.pending.lock().clear();
            live.conn.close(0, b"disconnect");
        }
    }

    async fn disconnect_if(&self, device_id: &str) {
        let matches = self
            .live
            .lock()
            .await
            .as_ref()
            .is_some_and(|l| l.computer.device_id == device_id);
        if matches {
            self.disconnect_all().await;
        }
    }

    pub async fn connection_status(&self) -> ActiveConnectionStatus {
        let guard = self.live.lock().await;
        let Some(live) = guard.as_ref() else {
            return ActiveConnectionStatus {
                connected: false,
                connection_id: 0,
                device_id: None,
                name: None,
                metrics: None,
                state: None,
            };
        };
        let connected = !live.stop.is_cancelled();
        let state = if connected {
            live.state.lock().clone()
        } else {
            None
        };
        ActiveConnectionStatus {
            connected,
            connection_id: live.connection_id,
            device_id: Some(live.computer.device_id.clone()),
            name: Some(live.computer.name.clone()),
            metrics: Some(live.conn.metrics()),
            state,
        }
    }

    pub async fn request(&self, method: &str, params: Value) -> Result<Value, String> {
        self.request_on(None, method, params).await
    }

    pub async fn request_on(
        &self,
        expected: Option<u64>,
        method: &str,
        params: Value,
    ) -> Result<Value, String> {
        let (tx, pending, conn, stop) = {
            let guard = self.live.lock().await;
            let live = guard
                .as_ref()
                .filter(|l| {
                    !l.stop.is_cancelled() && expected.is_none_or(|id| l.connection_id == id)
                })
                .ok_or("connection expired")?;
            if !matches!(method, "open" | "close" | "receipt") {
                if let Some(sid) = params["session"].as_str() {
                    let serial = params["serial"].as_u64().ok_or("missing view")?;
                    if !live.subscription.lock().ready(sid, serial) {
                        return Err("expired view".into());
                    }
                }
            }
            if (method == "away" && params["away"] == true) || method == "close" {
                if let Some(view) = live
                    .subscription
                    .lock()
                    .snapshot()
                    .filter(|v| v["hydrated"] == true)
                {
                    if let Some(sid) = view["session_id"].as_str() {
                        self.store
                            .save_cached_session(&live.computer.device_id, sid, view.clone());
                    }
                }
            }
            (
                live.tx.clone(),
                live.pending.clone(),
                live.conn.clone(),
                live.stop.clone(),
            )
        };
        let id = self.next_id.fetch_add(1, Ordering::Relaxed);
        let sid = params["session"].as_str().unwrap_or_default().to_owned();
        let serial = params["serial"].as_u64().unwrap_or_default();
        let message = RpcMessage::Request {
            id,
            m: method.into(),
            p: params,
        };
        let call = async {
            if remote_protocol::is_bulk_method(method) {
                let payload = serde_json::to_vec(&message).map_err(|e| e.to_string())?;
                let raw = conn
                    .bulk_exchange(&payload)
                    .await
                    .map_err(|e| format!("unknown: {e}"))?;
                return match serde_json::from_slice(&raw).map_err(|e| format!("unknown: {e}"))? {
                    RpcMessage::Response { r: Some(val), .. } => Ok(val),
                    RpcMessage::Response { e: Some(err), .. } => {
                        Err(format!("{}: {}", err.code, err.message))
                    }
                    _ => Err("unknown: invalid response".into()),
                };
            }
            let (reply, rx) = oneshot::channel();
            pending.lock().insert(
                id,
                Waiting {
                    reply,
                    method: method.into(),
                    sid,
                    serial,
                },
            );
            tx.send(message).map_err(|_| "control stream closed")?;
            rx.await.map_err(|_| "unknown: disconnected")?
        };
        let result = tokio::select! {
            biased;
            outcome=tokio::time::timeout(Duration::from_secs(30),call)=>outcome.unwrap_or_else(|_|Err("unknown: timeout".into())),
            _=stop.cancelled()=>Err("unknown: disconnected".into()),
        };
        pending.lock().remove(&id);
        result
    }

    pub async fn list_skills(&self, client: Option<String>) -> Result<Vec<LinkSkill>, String> {
        let val = self.request("skills", json!({ "client": client })).await?;
        serde_json::from_value(
            val.get("skills")
                .cloned()
                .unwrap_or(Value::Array(Vec::new())),
        )
        .map_err(|e| e.to_string())
    }

    pub async fn launch_cursor(&self) -> Result<Value, String> {
        self.request("launchCursor", json!({})).await
    }

    pub async fn list_files(
        &self,
        workspace: &str,
        path: &str,
    ) -> Result<Vec<LinkFileEntry>, String> {
        let val = self
            .request("files", json!({ "workspace": workspace, "path": path }))
            .await?;
        serde_json::from_value(
            val.get("entries")
                .cloned()
                .unwrap_or(Value::Array(Vec::new())),
        )
        .map_err(|e| e.to_string())
    }

    pub async fn read_file(&self, workspace: &str, path: &str) -> Result<Value, String> {
        self.request("read", json!({ "workspace": workspace, "path": path }))
            .await
    }

    pub async fn read_image(&self, workspace: &str, path: &str) -> Result<Value, String> {
        self.request("image", json!({ "workspace": workspace, "path": path }))
            .await
    }

    pub async fn search_files(
        &self,
        workspace: &str,
        query: &str,
    ) -> Result<Vec<LinkFileEntry>, String> {
        let val = self
            .request(
                "searchFiles",
                json!({ "workspace": workspace, "query": query }),
            )
            .await?;
        serde_json::from_value(
            val.get("entries")
                .cloned()
                .unwrap_or(Value::Array(Vec::new())),
        )
        .map_err(|e| e.to_string())
    }

    pub async fn git_diff(
        &self,
        workspace: &str,
        path: Option<String>,
    ) -> Result<LinkGitDiff, String> {
        let val = self
            .request(
                "diff",
                json!({ "workspace": workspace, "path": path.unwrap_or_default() }),
            )
            .await?;
        serde_json::from_value(val).map_err(|e| e.to_string())
    }
}

fn mobile_platform() -> &'static str {
    if cfg!(target_os = "ios") {
        "ios"
    } else if cfg!(target_os = "android") {
        "android"
    } else {
        "desktop"
    }
}

fn now_ms() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as i64)
        .unwrap_or(0)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn direct_connection_checks_identity_and_drains_pending_on_disconnect() {
        let identity = DeviceIdentity::generate();
        let id = identity.device_id();
        let dir = std::env::temp_dir().join(format!("mobile-test-{id}"));
        let store = MobileStore::new(dir.clone());
        let client = MobileLinkClient::new(store.clone(), None).unwrap();
        let node = LinkNode::bind(LinkNodeConfig {
            identity,
            relay_mode: RelayModeConfig::DirectOnly {
                udp_port: 0,
                public_address: None,
            },
            preferred_udp_port: None,
        })
        .await
        .unwrap();
        let addrs = vec![format!("localhost:{}", node.bound_udp_port().unwrap())];
        store
            .upsert_computer(PairedComputer {
                device_id: id.clone(),
                name: "test".into(),
                direct_only: true,
                relays: vec![],
                addrs: addrs.clone(),
                paired_at_ms: 0,
                last_connected_ms: None,
            })
            .unwrap();
        let host = tokio::spawn(async move {
            let conn = node.accept().await.unwrap().unwrap();
            let (mut send, mut recv) = conn.accept_bi().await.unwrap();
            for method in ["hello", "state", "open", "answer"] {
                let raw = read_frame(&mut recv).await.unwrap().unwrap();
                let RpcMessage::Request { id, m, p } = serde_json::from_slice(&raw).unwrap() else {
                    panic!()
                };
                assert_eq!(method, m);
                let reply = match method {
                    "hello" => {
                        assert_eq!(p["version"], LINK_PROTOCOL_VERSION);
                        json!({"device":{"device_id":node.device_id(),"name":"test","direct_only":true,"protocol_version":LINK_PROTOCOL_VERSION,"addrs":addrs}})
                    }
                    "state" => json!({"clients":[],"sessions":[],"workspaces":[],"models":[]}),
                    "open" => {
                        json!({"session_id":"s","serial":3,"start":0,"count":0,"partial":false,"hydrated":true})
                    }
                    _ => {
                        conn.close(1, b"disconnect during answer");
                        break;
                    }
                };
                write_frame(
                    &mut send,
                    &serde_json::to_vec(&json!({"id":id,"r":reply})).unwrap(),
                )
                .await
                .unwrap();
            }
            node.close().await;
        });
        let status = tokio::time::timeout(
            Duration::from_secs(10),
            client.connect_computer(&id, "phone".into(), vec![]),
        )
        .await
        .unwrap()
        .unwrap();
        assert_eq!(status.metrics.unwrap().dns_resolved, Some(true));
        let cid = Some(status.connection_id);
        let params = json!({"session":"s","serial":3});
        assert!(client
            .request_on(Some(0), "open", params.clone())
            .await
            .is_err());
        let view = client
            .request_on(cid, "open", params.clone())
            .await
            .unwrap();
        assert_eq!(view["hydrated"], true);
        assert!(client
            .request_on(cid, "answer", json!({"session":"s","serial":1}))
            .await
            .is_err());
        let err = tokio::time::timeout(
            Duration::from_secs(5),
            client.request_on(cid, "answer", params),
        )
        .await
        .unwrap()
        .unwrap_err();
        assert!(err.contains("unknown"));
        assert!(client
            .live
            .lock()
            .await
            .as_ref()
            .unwrap()
            .pending
            .lock()
            .is_empty());
        host.await.unwrap();
        assert!(client.connection_status().await.state.is_none());
        client.disconnect_all().await;
        std::fs::remove_dir_all(dir).unwrap();
    }
}
