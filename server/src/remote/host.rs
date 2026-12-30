//! Desktop iroh host: accepts E2EE QUIC mobile connections, advertises LAN mDNS,
//! enforces 4×3 safety-code pairing, and serves control + bulk RPC streams.
use std::{collections::HashMap, sync::Arc, time::Duration};

use mdns_sd::{ServiceDaemon, ServiceInfo};
use parking_lot::Mutex;
use remote_link::{
    compute_safety_code, read_frame, write_frame, ConnectionMetrics, DeviceIdentity,
    LinkConnection, LinkNode, LinkNodeConfig, PairingPayload, PairingToken, LINK_PROTOCOL_VERSION,
    MDNS_SERVICE_TYPE, PAIRING_TTL_SECS,
};
use remote_protocol::{LinkDeviceInfo, RpcError, RpcMessage};
use serde_json::{json, Value};
use tokio::sync::oneshot;
use tokio_util::sync::CancellationToken;

use crate::{
    storage::{RemoteControlSettings, Store},
    Error, Result,
};

use super::{
    access::Access,
    dispatch::{Channel, Controller, Dispatcher},
};

#[derive(Clone, Debug)]
pub struct PendingPairingView {
    pub device_id: String,
    pub name: String,
    pub platform: String,
    pub safety_code: String,
    pub approval_required: bool,
}

#[derive(Clone, Debug)]
pub struct ActivePairingQr {
    pub uri: String,
    pub svg: String,
    pub expires_at_secs: i64,
}

#[derive(Clone, Debug)]
pub struct ConnectedPhoneView {
    pub device_id: String,
    pub away: bool,
    pub metrics: ConnectionMetrics,
}

struct PairingWait {
    cancelled: CancellationToken,
    expires: i64,
    approval: Option<oneshot::Receiver<bool>>,
}

struct PendingApproval {
    _cancel: tokio_util::sync::DropGuard,
    view: PendingPairingView,
    /// Present for nearby-discovery pairing (awaits desktop user clicking Allow/Reject).
    decision_tx: Option<oneshot::Sender<bool>>,
}

struct ConnectedClient {
    conn_id: u64,
    conn: LinkConnection,
    channel: Channel,
    unpaired: CancellationToken,
}

#[derive(Default)]
struct HostState {
    pairing_token: Option<PairingToken>,
    pairing_qr: Option<ActivePairingQr>,
    pending: Option<PendingApproval>,
    connected: HashMap<String, ConnectedClient>,
    next_conn_id: u64,
    mdns: Option<(ServiceDaemon, String)>,
}

impl HostState {
    fn begin_pairing(
        &mut self,
        view: PendingPairingView,
        supplied: Option<&str>,
    ) -> std::result::Result<PairingWait, (&'static str, &'static str)> {
        let Some(token) = self.pairing_token.as_ref().filter(|t| !t.is_expired()) else {
            return Err((
                if view.approval_required {
                    "notPairing"
                } else {
                    "unpaired"
                },
                "Device is not paired",
            ));
        };
        if self.pending.is_some() {
            return Err(("busy", "Another device is currently pairing"));
        }
        let (decision_tx, approval) = if view.approval_required {
            let (tx, rx) = oneshot::channel();
            (Some(tx), Some(rx))
        } else if supplied.is_some_and(|s| token.verify(s)) {
            (None, None)
        } else {
            return Err(("unpaired", "Invalid or expired pairing token"));
        };
        let cancelled = CancellationToken::new();
        self.pending = Some(PendingApproval {
            view,
            decision_tx,
            _cancel: cancelled.clone().drop_guard(),
        });
        Ok(PairingWait {
            cancelled,
            expires: token.expires_at_secs(),
            approval,
        })
    }

    // Dropping the pending entry cancels its one owner. Old connections must
    // never consume a newer QR or dismiss another phone's confirmation.
    fn finish_pairing(&mut self, wait: &PairingWait, accepted: bool) -> bool {
        if wait.cancelled.is_cancelled() || self.pending.is_none() {
            return false;
        }
        self.pending = None;
        if !accepted || !self.pairing_token.as_ref().is_some_and(|t| !t.is_expired()) {
            return false;
        }
        self.pairing_token = None;
        self.pairing_qr = None;
        true
    }

    fn next_connection_id(&mut self) -> u64 {
        self.next_conn_id = self.next_conn_id.wrapping_add(1).max(1);
        self.next_conn_id
    }

    fn unregister_if_matching(&mut self, device_id: &str, conn_id: u64) -> bool {
        if self
            .connected
            .get(device_id)
            .is_some_and(|c| c.conn_id == conn_id)
        {
            self.connected.remove(device_id);
            true
        } else {
            false
        }
    }
}

#[derive(Clone)]
pub struct RemoteHost {
    node: LinkNode,
    store: Store,
    dispatch: Dispatcher,
    settings: Arc<parking_lot::RwLock<RemoteControlSettings>>,
    state: Arc<Mutex<HostState>>,
    stop: CancellationToken,
}

impl RemoteHost {
    pub(super) async fn start(
        store: Store,
        dispatch: Dispatcher,
        identity: DeviceIdentity,
        settings: RemoteControlSettings,
    ) -> Result<Self> {
        let node = LinkNode::bind(LinkNodeConfig {
            identity: identity.clone(),
            relay_mode: settings.to_relay_mode_config(),
            preferred_udp_port: (settings.direct_udp_port > 0).then_some(settings.direct_udp_port),
        })
        .await
        .map_err(|error| Error::Config(format!("start iroh remote host: {error}")))?;

        dispatch
            .bridge
            .set_desktop_identity(identity.device_id(), settings.device_name.clone());

        let stop = CancellationToken::new();
        let host = Self {
            node,
            dispatch,
            store,
            settings: Arc::new(parking_lot::RwLock::new(settings)),
            state: Arc::new(Mutex::new(HostState::default())),
            stop: stop.clone(),
        };

        host.sync_mdns_advert();
        host.spawn_accept_loop();
        Ok(host)
    }

    pub fn set_exposed_clients(&self, clients: Vec<control_api::HarnessClient>) {
        self.settings.write().exposed_clients = clients.clone();
        self.dispatch.bridge.set_exposed_clients(clients);
    }

    pub fn recent_audit(&self) -> Vec<super::bridge::RemoteAuditEntry> {
        self.dispatch.bridge.recent_audit()
    }

    pub fn device_id(&self) -> String {
        self.node.device_id()
    }

    pub fn fingerprint(&self) -> String {
        self.node.identity().fingerprint()
    }

    pub fn relay_urls(&self) -> Vec<String> {
        self.node.relay_urls()
    }

    pub fn direct_addrs(&self) -> Vec<String> {
        self.node.direct_addrs()
    }

    pub fn pending_pairing(&self) -> Option<PendingPairingView> {
        self.state.lock().pending.as_ref().map(|p| p.view.clone())
    }

    pub fn active_qr(&self) -> Option<ActivePairingQr> {
        let mut guard = self.state.lock();
        if guard
            .pairing_token
            .as_ref()
            .is_some_and(PairingToken::is_expired)
        {
            guard.pairing_token = None;
            guard.pairing_qr = None;
            guard.pending = None;
        }
        guard.pairing_qr.clone()
    }

    pub fn connected_phones(&self) -> Vec<ConnectedPhoneView> {
        self.state
            .lock()
            .connected
            .iter()
            .map(|(id, client)| ConnectedPhoneView {
                device_id: id.clone(),
                away: client
                    .channel
                    .away
                    .load(std::sync::atomic::Ordering::Acquire),
                metrics: client.conn.metrics(),
            })
            .collect()
    }

    pub fn start_pairing(&self) -> Result<ActivePairingQr> {
        let token = PairingToken::generate(PAIRING_TTL_SECS);
        let payload = PairingPayload {
            direct_only: self.node.direct_only(),
            expires: token.expires_at_secs(),
            k: self.node.identity().public_b64url(),
            t: token.encoded(),
            r: if self.node.direct_only() {
                Vec::new()
            } else {
                self.node.relay_urls().into_iter().take(1).collect()
            },
            a: self.node.pairing_direct_addrs(),
        };
        let uri = payload
            .to_uri()
            .map_err(|error| Error::Config(format!("encode pairing URI: {error}")))?;
        let svg = qrcode::QrCode::with_error_correction_level(&uri, qrcode::EcLevel::L)
            .map_err(|error| Error::Config(format!("render pairing QR: {error}")))?
            .render::<qrcode::render::svg::Color>()
            .quiet_zone(true)
            .min_dimensions(240, 240)
            .dark_color(qrcode::render::svg::Color("#000000"))
            .light_color(qrcode::render::svg::Color("#ffffff"))
            .build();
        let qr = ActivePairingQr {
            uri,
            svg,
            expires_at_secs: token.expires_at_secs(),
        };
        {
            let mut guard = self.state.lock();
            guard.pending = None;
            guard.pairing_token = Some(token);
            guard.pairing_qr = Some(qr.clone());
        }
        self.sync_mdns_advert();
        Ok(qr)
    }

    pub fn cancel_pairing(&self) {
        let decision = {
            let mut guard = self.state.lock();
            guard.pairing_token = None;
            guard.pairing_qr = None;
            guard.pending.take().and_then(|p| p.decision_tx)
        };
        if let Some(tx) = decision {
            let _ = tx.send(false);
        }
        self.sync_mdns_advert();
    }

    pub fn decide_pending_pairing(&self, approve: bool) -> Result<()> {
        let tx = self
            .state
            .lock()
            .pending
            .as_mut()
            .and_then(|p| p.decision_tx.take())
            .ok_or_else(|| Error::Config("no pending nearby pairing request".into()))?;
        let _ = tx.send(approve);
        Ok(())
    }

    pub fn disconnect_device(&self, device_id: &str) {
        let client = {
            let mut state = self.state.lock();
            if let Some(current) = state.connected.get(device_id) {
                current.unpaired.cancel();
                current.channel.stop.cancel();
            }
            state.connected.remove(device_id)
        };
        self.refresh_phone_activity();
        if let Some(client) = client {
            client.channel.close();
        }
    }

    pub async fn shutdown(self) {
        self.stop.cancel();
        let mdns = self.state.lock().mdns.take();
        if let Some((daemon, fullname)) = mdns {
            let _ = daemon.unregister(&fullname);
            let _ = daemon.shutdown();
        }
        let conns: Vec<LinkConnection> = self
            .state
            .lock()
            .connected
            .drain()
            .map(|(_, c)| c.conn)
            .collect();
        for conn in conns {
            conn.close(0, b"shutdown");
        }
        self.node.close().await;
    }

    fn sync_mdns_advert(&self) {
        let settings = self.settings.read().clone();
        let mut guard = self.state.lock();
        if let Some((daemon, fullname)) = guard.mdns.take() {
            let _ = daemon.unregister(&fullname);
            let _ = daemon.shutdown();
        }
        if !settings.lan_discovery {
            return;
        }
        let port = self
            .node
            .bound_udp_port()
            .unwrap_or(settings.direct_udp_port.max(1));
        let Ok(daemon) = ServiceDaemon::new() else {
            return;
        };
        let is_pairing = guard
            .pairing_token
            .as_ref()
            .is_some_and(|t| !t.is_expired());
        let pubkey = self.node.identity().public_b64url();
        let props = [
            ("v", LINK_PROTOCOL_VERSION.to_string()),
            ("k", pubkey),
            ("p", if is_pairing { "1" } else { "0" }.to_owned()),
        ];
        // DNS labels are limited to 63 bytes. Keep the user-facing name in the service instance.
        let mut instance = settings.device_name.replace('.', "-");
        instance.truncate(instance.floor_char_boundary(63));
        let host_label = format!("crbyok-{}.local.", &self.node.device_id()[..16]);
        if let Ok(info) = ServiceInfo::new(
            MDNS_SERVICE_TYPE,
            &instance,
            &host_label,
            "",
            port,
            &props[..],
        ) {
            let fullname = info.get_fullname().to_owned();
            if daemon.register(info.enable_addr_auto()).is_ok() {
                guard.mdns = Some((daemon, fullname));
            }
        }
    }

    fn refresh_phone_activity(&self) {
        let active = self
            .state
            .lock()
            .connected
            .iter()
            .filter(|(_, c)| !c.channel.away.load(std::sync::atomic::Ordering::Acquire))
            .map(|(d, _)| d.clone())
            .collect();
        self.dispatch.bridge.set_active_phones(active);
    }

    fn spawn_accept_loop(&self) {
        let host = self.clone();
        tokio::spawn(async move {
            loop {
                tokio::select! {
                    _ = host.stop.cancelled() => break,
                    incoming = host.node.accept() => {
                        let Some(result) = incoming else { break };
                        match result {
                            Ok(conn) => {
                                let h = host.clone();
                                tokio::spawn(async move {
                                    if let Err(error) = h.serve_connection(conn).await {
                                        tracing::debug!(%error, "remote phone connection ended");
                                    }
                                });
                            }
                            Err(error) => {
                                tracing::warn!(%error, "failed to accept iroh connection");
                            }
                        }
                    }
                }
            }
        });
    }

    async fn serve_connection(&self, conn: LinkConnection) -> Result<()> {
        let (mut ctrl_send, mut ctrl_recv) = conn
            .accept_bi()
            .await
            .map_err(|error| Error::Protocol(error.to_string()))?;

        let peer_device_id = conn.remote_device_id();
        let peer_pubkey = conn.remote_public_bytes();
        let desktop_pubkey = self.node.identity().public_bytes();

        // 1. Expect `hello` on the control stream.
        let Some(first_raw) = read_frame(&mut ctrl_recv)
            .await
            .map_err(|error| Error::Protocol(error.to_string()))?
        else {
            return Ok(());
        };
        let first: RpcMessage = serde_json::from_slice(&first_raw)?;
        let (hello_id, params) = match first {
            RpcMessage::Request { id, m, p } if m == "hello" => (id, p),
            _ => return Ok(()),
        };

        if params["version"].as_u64() != Some(LINK_PROTOCOL_VERSION.into()) {
            send_rpc_error(
                &mut ctrl_send,
                hello_id,
                "version",
                "Update desktop and mobile to matching versions",
            )
            .await?;
            return Ok(());
        }
        let phone_name = params
            .get("name")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .unwrap_or("Mobile Device")
            .chars()
            .take(48)
            .collect::<String>();
        let phone_platform = params
            .get("platform")
            .and_then(Value::as_str)
            .unwrap_or("other")
            .to_owned();
        let token_supplied = params.get("token").and_then(Value::as_str);
        let nearby_request = params
            .get("request")
            .and_then(Value::as_bool)
            .unwrap_or(false);

        let already_paired = self
            .store
            .get_remote_device(&peer_device_id)
            .await?
            .is_some();
        let pairing = if already_paired && token_supplied.is_none() && !nearby_request {
            None
        } else {
            let decision = self.state.lock().begin_pairing(
                PendingPairingView {
                    device_id: peer_device_id.clone(),
                    name: phone_name.clone(),
                    platform: phone_platform.clone(),
                    safety_code: compute_safety_code(&desktop_pubkey, &peer_pubkey),
                    approval_required: nearby_request && token_supplied.is_none(),
                },
                token_supplied,
            );
            match decision {
                Ok(wait) => Some(wait),
                Err((code, msg)) => {
                    send_rpc_error(&mut ctrl_send, hello_id, code, msg).await?;
                    return Ok(());
                }
            }
        };
        let device_info = self.device_info();
        let hello = send_rpc_ok(
            &mut ctrl_send,
            hello_id,
            json!({
                "device": device_info,
                "pairing": pairing.is_some(),
                "approval": pairing.as_ref().is_some_and(|w| w.approval.is_some()),
            }),
        )
        .await;
        if let Err(e) = hello {
            if let Some(wait) = pairing {
                self.state.lock().finish_pairing(&wait, false);
            }
            return Err(e);
        }
        if let Some(wait) = pairing {
            if !self
                .complete_pairing(
                    &mut ctrl_send,
                    &mut ctrl_recv,
                    &peer_device_id,
                    &phone_name,
                    &phone_platform,
                    wait,
                )
                .await?
            {
                return Ok(());
            }
        } else {
            let _ = self
                .store
                .touch_remote_device(&peer_device_id, &phone_name)
                .await;
        }

        // 3. Register connected session and launch writer + event forwarders + bulk stream acceptor.
        let conn_stop = self.stop.child_token();
        let (channel, mut events_rx) = self.dispatch.channel(
            Controller::Native(peer_device_id.clone()),
            phone_name,
            Access::Native,
            conn_stop.clone(),
        );
        let unpaired = CancellationToken::new();
        let (conn_id, superseded) = {
            let mut guard = self.state.lock();
            let conn_id = guard.next_connection_id();
            // Invalidate the old generation before the replacement becomes visible.
            if let Some(old) = guard.connected.get(&peer_device_id) {
                old.channel.stop.cancel();
            }
            let prev = guard.connected.insert(
                peer_device_id.clone(),
                ConnectedClient {
                    conn_id,
                    conn: conn.clone(),
                    channel: channel.clone(),
                    unpaired: unpaired.clone(),
                },
            );
            (conn_id, prev)
        };
        if let Some(prev) = superseded {
            prev.channel.close();
            prev.conn.close(0, b"superseded");
        }
        self.refresh_phone_activity();

        let writer_channel = channel.clone();
        // Control stream writer task.
        let write_stop = conn_stop.clone();
        let writer_unpaired = unpaired.clone();
        let mut writer_task = tokio::spawn(async move {
            loop {
                tokio::select! {
                    biased;
                    _ = writer_unpaired.cancelled() => {
                        let event = RpcMessage::Event {ev: "unpaired".into(), d: json!({})};
                        if let Ok(bytes) = serde_json::to_vec(&event) {
                            let _ = write_frame(&mut ctrl_send, &bytes).await;
                            let _ = ctrl_send.finish();
                            let _ = ctrl_send.stopped().await;
                        }
                        break;
                    }
                    _ = write_stop.cancelled() => break,
                    msg = events_rx.recv() => {
                        let Some(msg) = msg else { break };
                        if !writer_channel.push_allowed(&msg){continue;}
                        let Ok(bytes) = serde_json::to_vec(&msg) else { continue };
                        if write_frame(&mut ctrl_send, &bytes).await.is_err() {
                            write_stop.cancel();
                            break;
                        }
                    }
                }
            }
        });

        // Bulk stream acceptor task (files / read / diff / image / searchFiles / sendWithImages).
        let bulk_host = channel.clone();
        let bulk_conn = conn.clone();
        let bulk_stop = conn_stop.clone();

        let bulk_task = tokio::spawn(async move {
            loop {
                tokio::select! {
                    _ = bulk_stop.cancelled() => break,
                    bi = bulk_conn.accept_bi() => {
                        let Ok((mut send, mut recv)) = bi else { break };

                        let h = bulk_host.clone();

                        tokio::spawn(async move {
                            if let Ok(Some(raw)) = read_frame(&mut recv).await {
                                if let Ok(RpcMessage::Request { id, m, p }) = serde_json::from_slice(&raw) {
                                    if !remote_protocol::is_bulk_method(&m){return;}
                                    let reply=h.dispatch(id,&m,p).await;
                                    if h.stop.is_cancelled(){return;}
                                    if let Ok(bytes) = serde_json::to_vec(&reply) {
                                        let _ = write_frame(&mut send, &bytes).await;
                                    }
                                    let _ = send.finish();
                                }
                            }
                        });
                    }
                }
            }
        });

        let push_task = channel.push_loop();
        // Control stream reader loop.
        loop {
            tokio::select! {
                _ = conn_stop.cancelled() => break,
                frame = read_frame(&mut ctrl_recv) => {
                    let Ok(Some(raw)) = frame else { break };
                    let Ok(RpcMessage::Request { id, m, p }) = serde_json::from_slice(&raw) else {
                        continue;
                    };
                    if !channel.enqueue(id,&m,p).await{break;}
                    if m=="away"{self.refresh_phone_activity();}
                    if m == "unpair" {
                        // Let the peer receive the acknowledgement before it closes.
                        let _=tokio::time::timeout(Duration::from_secs(2),read_frame(&mut ctrl_recv)).await;
                        break;
                    }
                }
            }
        }

        channel.close();
        if unpaired.is_cancelled() {
            // Bounded best-effort notification, after revoking all RPC access.
            let _ = tokio::time::timeout(Duration::from_secs(1), &mut writer_task).await;
            conn.close(1, b"unpaired");
        }
        writer_task.abort();
        bulk_task.abort();
        push_task.abort();
        self.state
            .lock()
            .unregister_if_matching(&peer_device_id, conn_id);
        self.refresh_phone_activity();
        Ok(())
    }

    async fn complete_pairing<S, R>(
        &self,
        send: &mut S,
        recv: &mut R,
        device_id: &str,
        name: &str,
        platform: &str,
        mut wait: PairingWait,
    ) -> Result<bool>
    where
        S: tokio::io::AsyncWrite + Unpin,
        R: tokio::io::AsyncRead + Unpin,
    {
        let deadline = Duration::from_secs(
            (wait.expires - remote_link::pairing::now_unix_secs()).max(0) as u64,
        );
        let approval = wait.approval.take();
        let confirm = async {
            let raw = read_frame(recv).await.ok()??;
            let RpcMessage::Request { id, m, .. } = serde_json::from_slice(&raw).ok()? else {
                return None;
            };
            let approved = m == "confirm"
                && match approval {
                    Some(rx) => tokio::select! {
                        res=rx=>res.unwrap_or(false),
                        _=read_frame(recv)=>false,
                    },
                    None => true,
                };
            Some((id, approved))
        };
        let reply = tokio::select! {
            _=self.stop.cancelled()=>None,
            _=wait.cancelled.cancelled()=>None,
            res=tokio::time::timeout(deadline,confirm)=>res.ok().flatten(),
        };
        let accepted = self
            .state
            .lock()
            .finish_pairing(&wait, reply.is_some_and(|(_, approve)| approve));
        self.sync_mdns_advert();
        let Some((id, _)) = reply else {
            return Ok(false);
        };
        if !accepted {
            send_rpc_error(send, id, "rejected", "Pairing was cancelled or expired").await?;
            return Ok(false);
        }
        self.store
            .upsert_remote_device(device_id, name, platform)
            .await?;
        send_rpc_ok(send, id, json!({"paired":true})).await?;
        Ok(true)
    }

    fn device_info(&self) -> LinkDeviceInfo {
        let settings = self.settings.read();
        LinkDeviceInfo {
            device_id: self.node.device_id(),
            name: settings.device_name.clone(),
            protocol_version: LINK_PROTOCOL_VERSION,
            direct_only: self.node.direct_only(),
            relays: self.node.relay_urls(),
            addrs: self.node.direct_addrs(),
        }
    }
}

async fn send_rpc_ok<S: tokio::io::AsyncWrite + Unpin>(
    send: &mut S,
    id: u64,
    value: Value,
) -> Result<()> {
    let bytes = serde_json::to_vec(&RpcMessage::Response {
        id,
        r: Some(value),
        e: None,
    })?;
    write_frame(send, &bytes)
        .await
        .map_err(|error| Error::Protocol(error.to_string()))
}

async fn send_rpc_error<S: tokio::io::AsyncWrite + Unpin>(
    send: &mut S,
    id: u64,
    code: &str,
    message: &str,
) -> Result<()> {
    let bytes = serde_json::to_vec(&RpcMessage::Response {
        id,
        r: None,
        e: Some(RpcError {
            code: code.into(),
            message: message.into(),
        }),
    })?;
    write_frame(send, &bytes)
        .await
        .map_err(|error| Error::Protocol(error.to_string()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cancelled_and_replaced_pairings_cannot_consume_the_current_confirmation() {
        let mut state = HostState {
            pairing_token: Some(PairingToken::generate(60)),
            ..Default::default()
        };
        let view = PendingPairingView {
            device_id: "a".into(),
            name: "phone".into(),
            platform: "ios".into(),
            safety_code: "demo".into(),
            approval_required: false,
        };
        let key = state.pairing_token.as_ref().unwrap().encoded();
        let first = state.begin_pairing(view.clone(), Some(&key)).unwrap();
        state.pending = None;
        assert!(first.cancelled.is_cancelled());
        let second = state.begin_pairing(view.clone(), Some(&key)).unwrap();
        assert!(!state.finish_pairing(&first, true));
        assert!(state.pending.is_some());
        assert!(state.finish_pairing(&second, true));
        assert!(!state.finish_pairing(&second, true));
        assert!(state.pairing_token.is_none());
        state.pairing_token = Some(PairingToken::generate(60));
        let nearby = state
            .begin_pairing(
                PendingPairingView {
                    approval_required: true,
                    ..view
                },
                None,
            )
            .unwrap();
        state.pairing_token = None;
        assert!(!state.finish_pairing(&nearby, true));
        assert!(state.pending.is_none());
    }
}
