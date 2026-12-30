//! Shared RPC execution, ordered subscriptions and per-session write exclusion.
use super::{access::Access, bridge::CursorRemoteBridge, tasks, workspace};
use crate::{storage::Store, Error, Result};
use parking_lot::Mutex;
use remote_protocol::{
    is_bulk_method, LinkImageAttachment, LinkModelParams, LinkVerdict, RpcError, RpcMessage,
    SessionMirrorHost,
};
use serde_json::{json, Value};
use std::{
    collections::{HashMap, VecDeque},
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc, Weak,
    },
    time::Duration,
};
use tokio::sync::mpsc;
use tokio_util::sync::CancellationToken;

#[derive(Clone, Default)]
pub struct WriteLocks(Arc<Mutex<HashMap<String, Weak<tokio::sync::Mutex<()>>>>>);
impl WriteLocks {
    pub fn acquire(&self, sid: &str) -> Result<tokio::sync::OwnedMutexGuard<()>> {
        let mut writes = self.0.lock();
        writes.retain(|_, v| v.strong_count() > 0);
        let entry = writes.entry(sid.into()).or_default();
        let lock = entry.upgrade().unwrap_or_default();
        *entry = Arc::downgrade(&lock);
        lock.try_lock_owned()
            .map_err(|_| Error::Config("operation in progress".into()))
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Controller {
    Native(String),
    Web(String, u64),
}

type Receipts = VecDeque<(Controller, String, Value)>;

#[derive(Clone)]
pub(super) struct Dispatcher {
    pub bridge: CursorRemoteBridge,
    store: Store,
    writes: WriteLocks,
    receipts: Arc<Mutex<Receipts>>,
}

#[derive(Clone)]
pub(super) struct Channel {
    dispatcher: Dispatcher,
    controller: Controller,
    name: String,
    access: Access,
    pub stop: CancellationToken,
    pub events: mpsc::Sender<RpcMessage>,
    pub away: Arc<AtomicBool>,
    mirrors: Views,
    last_web_serial: Arc<Mutex<u64>>,
    order: Arc<tokio::sync::Mutex<()>>,
}

impl Dispatcher {
    pub fn new(store: Store, bridge: CursorRemoteBridge) -> Self {
        Self {
            store,
            bridge,
            writes: WriteLocks::default(),
            receipts: Default::default(),
        }
    }
    pub fn channel(
        &self,
        controller: Controller,
        name: String,
        access: Access,
        stop: CancellationToken,
    ) -> (Channel, mpsc::Receiver<RpcMessage>) {
        // Only the authenticated transport constructs this pair. Never infer it from RPC fields.
        assert!(matches!(
            (&controller, &access),
            (Controller::Native(_), Access::Native) | (Controller::Web(_, _), Access::Web(_))
        ));
        let (events, rx) = mpsc::channel(64);
        let channel = Channel {
            dispatcher: self.clone(),
            controller,
            name,
            access,
            stop,
            events,
            away: Default::default(),
            mirrors: Default::default(),
            last_web_serial: Default::default(),
            order: Default::default(),
        };
        (channel, rx)
    }
}
struct SessionView {
    mirror: SessionMirrorHost,
    output: Option<(String, tokio_util::sync::DropGuard)>,
    serial: u64,
    hydrated: bool,
    window: Option<usize>,
}
type Views = Arc<Mutex<HashMap<String, SessionView>>>;

// Bulk streams can finish reading after the user has closed or reopened a chat.
fn validate_view(mirrors: &Views, method: &str, params: &Value) -> Result<()> {
    if matches!(method, "open" | "close" | "receipt") {
        return Ok(());
    }
    if let Some(sid) = params["session"].as_str() {
        if !mirrors
            .lock()
            .get(sid)
            .is_some_and(|v| Some(v.serial) == params["serial"].as_u64() && v.hydrated)
        {
            return Err(Error::Config("expired view".into()));
        }
    }
    Ok(())
}

fn accept_serial(last: &mut u64, next: u64) -> Result<()> {
    if next <= *last || next > (1u64 << 53) - 1 {
        return Err(Error::Config("expired view".into()));
    }
    *last = next;
    Ok(())
}

impl SessionView {
    fn open(
        rec: super::bridge::SessionRecord,
        serial: u64,
        window: Option<usize>,
    ) -> (Self, Value) {
        let (mirror, delta) = SessionMirrorHost::open(
            rec.session_id.clone(),
            &rec.items,
            rec.state,
            rec.active_turn_id.clone(),
            rec.pending_interactions(),
            rec.context_usage,
            rec.mode,
            rec.file_changes,
            rec.queued_turns,
            window,
            None,
        );
        let mut payload = serde_json::to_value(delta).expect("session delta");
        payload["hydrated"] = json!(rec.hydrated);
        payload["before"] = json!(rec.older.len());
        payload["serial"] = json!(serial);
        (
            Self {
                mirror,
                output: None,
                serial,
                hydrated: rec.hydrated,
                window,
            },
            payload,
        )
    }
    fn update(&mut self, rec: super::bridge::SessionRecord) -> Option<Value> {
        if rec.hydrated != self.hydrated {
            let (new, payload) = Self::open(rec, self.serial, self.window);
            *self = new;
            return Some(payload);
        }
        let delta = self.mirror.diff(
            &rec.items,
            rec.state,
            rec.active_turn_id.clone(),
            rec.pending_interactions(),
            rec.context_usage,
            rec.mode,
            rec.file_changes,
            rec.queued_turns,
        )?;
        let mut payload = serde_json::to_value(delta).expect("session delta");
        payload["serial"] = json!(self.serial);
        Some(payload)
    }
}

const STATE_THROTTLE: Duration = Duration::from_millis(150);
const SESSION_THROTTLE: Duration = Duration::from_millis(40);

impl Channel {
    fn session_allowed(&self, sid: &str) -> bool {
        if matches!(self.access, Access::Native) {
            return true;
        }
        let bridge = &self.dispatcher.bridge;
        let live = bridge.allowed_workspaces();
        bridge.session_snapshot(sid).is_some_and(|s| {
            self.access.covers(&s.workspace_paths)
                && s.workspace_paths.iter().all(|p| live.contains(p))
        })
    }
    fn authorize(&self, method: &str, p: &Value) -> Result<()> {
        let denied = || Error::Config("remote request not authorized".into());
        if self.stop.is_cancelled() || !self.access.permits(method) {
            return Err(denied());
        }
        if matches!(self.access, Access::Native) {
            return Ok(());
        }
        if p["client"].as_str().is_some_and(|s| s != "cursor") || !p["automatic_turn"].is_null() {
            return Err(denied());
        }
        let workspace = p["workspace"].as_str();
        let sid = p["session"].as_str().filter(|s| !s.is_empty());
        if let Some(root) = workspace {
            if root.trim() != root
                || !self.access.covers(&[root.to_owned()])
                || !self
                    .dispatcher
                    .bridge
                    .allowed_workspaces()
                    .iter()
                    .any(|p| p == root)
            {
                return Err(denied());
            }
        }
        if let Some(sid) = sid {
            if !self.session_allowed(sid) {
                return Err(denied());
            }
        }
        let ok = match method {
            "state" | "away" | "receipt" | "skills" => true,
            "files" | "read" | "diff" | "searchFiles" | "image" => workspace.is_some(),
            "send" | "sendWithImages" => {
                sid.is_some() || (p["session"].is_null() && workspace.is_some())
            }
            _ => sid.is_some() && p["serial"].as_u64().is_some_and(|n| n > 0),
        };
        if !ok {
            return Err(denied());
        }
        Ok(())
    }

    async fn snapshot(&self) -> Result<Value> {
        let mut state = self.dispatcher.bridge.state_snapshot().await;
        self.access.filter(&mut state);
        Ok(serde_json::to_value(state)?)
    }
    pub fn close(&self) {
        self.stop.cancel();
        for (sid, _) in self.mirrors.lock().drain() {
            self.dispatcher.bridge.unsubscribe(&sid);
        }
    }
    pub fn push_allowed(&self, msg: &RpcMessage) -> bool {
        if self.stop.is_cancelled() {
            return false;
        }
        if let RpcMessage::Event { ev, d } = msg {
            if ev == "state" && matches!(self.access, Access::Web(_)) {
                let live = self.dispatcher.bridge.allowed_workspaces();
                return d["workspaces"].as_array().is_some_and(|ws| {
                    ws.iter().all(|w| {
                        w["path"].as_str().is_some_and(|root| {
                            live.iter().any(|r| r == root) && self.access.covers(&[root.to_owned()])
                        })
                    })
                }) && d["sessions"].as_array().is_some_and(|sessions| {
                    sessions.iter().all(|s| {
                        s["session_id"]
                            .as_str()
                            .is_some_and(|id| self.session_allowed(id))
                    })
                });
            }
            if ev == "output" || ev == "session" {
                let sid = d[if ev == "output" {
                    "session"
                } else {
                    "session_id"
                }]
                .as_str()
                .unwrap_or_default();
                return self.session_allowed(sid)
                    && self.mirrors.lock().get(sid).is_some_and(|v| {
                        Some(v.serial) == d["serial"].as_u64()
                            && (ev != "output"
                                || v.output.as_ref().is_some_and(|(sub, _)| {
                                    Some(sub.as_str()) == d["subscription"].as_str()
                                }))
                    });
            }
        }
        true
    }
    pub async fn dispatch(&self, id: u64, method: &str, p: Value) -> RpcMessage {
        if let Err(e) = self.authorize(method, &p) {
            return result_to_rpc(id, Err(e));
        }
        let reply = if is_bulk_method(method) {
            self.handle_bulk_request(&self.mirrors, id, method, p.clone())
                .await
        } else {
            result_to_rpc(
                id,
                self.handle_control_request_inner(&self.mirrors, method, p.clone())
                    .await,
            )
        };
        if let Err(e) = self.authorize(method, &p) {
            return result_to_rpc(id, Err(e));
        }
        reply
    }
    pub async fn enqueue(&self, id: u64, method: &str, p: Value) -> bool {
        let _order = if matches!(method, "open" | "close" | "earlier") {
            Some(self.order.lock().await)
        } else {
            None
        };
        let reply = self.dispatch(id, method, p).await;
        self.events.try_send(reply).is_ok()
    }
    pub fn push_loop(&self) -> tokio::task::JoinHandle<()> {
        let push_order = self.order.clone();
        let push_host = self.clone();
        let push_tx = self.events.clone();
        let push_mirrors = self.mirrors.clone();
        let push_stop = self.stop.clone();
        tokio::spawn(async move {
            let mut state_rx = push_host.dispatcher.bridge.subscribe_state();
            let mut session_rx = push_host.dispatcher.bridge.subscribe_session();
            let mut dirty_state = false;
            let mut dirty_sessions: std::collections::HashSet<String> =
                std::collections::HashSet::new();
            let mut state_tick = tokio::time::interval(STATE_THROTTLE);
            let mut session_tick = tokio::time::interval(SESSION_THROTTLE);
            loop {
                tokio::select! {
                    _ = push_stop.cancelled() => break,
                    res = state_rx.recv() => match res {
                        Ok(()) | Err(tokio::sync::broadcast::error::RecvError::Lagged(_)) => {
                            dirty_state = true;
                        }
                        Err(tokio::sync::broadcast::error::RecvError::Closed) => break,
                    },
                    res = session_rx.recv() => match res {
                        Ok(sid) => {
                            dirty_sessions.insert(sid);
                        }
                        Err(tokio::sync::broadcast::error::RecvError::Lagged(_)) => {
                            let open_ids: Vec<String> =
                                push_mirrors.lock().keys().cloned().collect();
                            dirty_sessions.extend(open_ids);
                        }
                        Err(tokio::sync::broadcast::error::RecvError::Closed) => break,
                    },
                    _ = state_tick.tick(), if dirty_state => {
                        dirty_state = false;
                        let Ok(snap)=push_host.snapshot().await else {continue};
                        if push_tx.try_send(RpcMessage::Event {
                            ev: "state".into(),
                            d:snap,
                        }).is_err(){push_stop.cancel();return;}
                    }
                    _ = session_tick.tick(), if !dirty_sessions.is_empty() => {
                        let _order=push_order.lock().await;
                        let ids: Vec<String> = dirty_sessions.drain().collect();
                        for sid in ids {
                            if !push_host.session_allowed(&sid){continue;}
                            if let Some(record) = push_host.dispatcher.bridge.session_snapshot(&sid) {
                                let delta=push_mirrors.lock().get_mut(&sid).and_then(|m|m.update(record));
                                if let Some(delta) = delta {
                                    if push_tx.try_send(RpcMessage::Event {
                                        ev: "session".into(),
                                        d: delta,
                                    }).is_err(){push_stop.cancel();return;}
                                }
                            }
                        }
                    }
                }
            }
        })
    }
    async fn handle_control_request_inner(
        &self,
        mirrors: &Views,
        method: &str,
        params: Value,
    ) -> Result<Value> {
        validate_view(mirrors, method, &params)?;
        let _guard = if matches!(
            method,
            "watchOutput"
                | "stopTask"
                | "organize"
                | "stop"
                | "cancelQueued"
                | "answer"
                | "keep"
                | "undo"
                | "openInIde"
        ) {
            Some(self.write_guard(&params).await?)
        } else {
            None
        };
        match method {
            "receipt" => Ok(self
                .receipt(params["operation"].as_str().unwrap_or_default())
                .unwrap_or(json!({"unknown":true}))),
            "state" => self.snapshot().await,
            "away" => {
                let away = params.get("away").and_then(Value::as_bool).unwrap_or(false);
                if away {
                    for v in mirrors.lock().values_mut() {
                        v.output = None;
                    }
                }
                self.away.store(away, Ordering::Release);
                Ok(json!({ "ok": true }))
            }
            "unpair" => {
                let Controller::Native(device_id) = &self.controller else {
                    return Err(Error::Config("not a native device".into()));
                };
                self.dispatcher
                    .store
                    .remove_remote_device(device_id)
                    .await?;
                Ok(json!({ "unpaired": true }))
            }
            "open" => {
                let sid = params
                    .get("session")
                    .and_then(Value::as_str)
                    .unwrap_or_default()
                    .to_owned();
                let window = params
                    .get("window")
                    .and_then(Value::as_u64)
                    .map(|v| v as usize);
                let serial = params["serial"].as_u64().unwrap_or_default();
                if !self.dispatcher.bridge.ready()
                    || params["epoch"].as_u64() != Some(self.dispatcher.bridge.epoch())
                {
                    return Err(Error::Config("Cursor is synchronizing".into()));
                }
                let rec = self
                    .dispatcher
                    .bridge
                    .session_snapshot(&sid)
                    .ok_or_else(|| Error::Config(format!("session not found: {sid}")))?;
                let mut views = mirrors.lock();
                if self.stop.is_cancelled() {
                    return Err(Error::Config("connection expired".into()));
                }
                if matches!(self.access, Access::Web(_)) {
                    // One active chat per browser connection. A close must not
                    // reset the serial and make a delayed frame valid again.
                    accept_serial(&mut self.last_web_serial.lock(), serial)?;
                    views.retain(|old, _| {
                        if old == &sid {
                            return true;
                        }
                        self.dispatcher.bridge.unsubscribe(old);
                        false
                    });
                }
                let (mirror, delta) = SessionView::open(rec, serial, window);
                if views.insert(sid.clone(), mirror).is_none() {
                    self.dispatcher.bridge.subscribe(&sid);
                } else {
                    self.dispatcher.bridge.ensure_attached(&sid);
                }
                Ok(delta)
            }
            "earlier" => {
                let sid = params
                    .get("session")
                    .and_then(Value::as_str)
                    .unwrap_or_default();
                let count = params.get("count").and_then(Value::as_u64).unwrap_or(50) as usize;
                let rec = self
                    .dispatcher
                    .bridge
                    .session_snapshot(sid)
                    .ok_or_else(|| Error::Config(format!("session not found: {sid}")))?;
                let mut guard = mirrors.lock();
                let mirror = guard
                    .get_mut(sid)
                    .filter(|v| {
                        Some(v.serial) == params["serial"].as_u64() && v.hydrated && rec.hydrated
                    })
                    .ok_or_else(|| Error::Config("resync: session is not open".into()))?;
                let (items, earlier) = mirror.mirror.load_earlier(&rec.items, count);
                Ok(json!({ "items": items, "earlier": earlier }))
            }
            "close" => {
                if let Some(sid) = params.get("session").and_then(Value::as_str) {
                    let mut views = mirrors.lock();
                    if views
                        .get(sid)
                        .is_some_and(|v| Some(v.serial) == params["serial"].as_u64())
                    {
                        views.remove(sid);
                        self.dispatcher.bridge.unsubscribe(sid);
                    }
                }
                Ok(json!({ "ok": true }))
            }
            "organize" | "stopTask" | "watchOutput" | "unwatchOutput" => {
                let sid = params["session"]
                    .as_str()
                    .ok_or_else(|| Error::Config("missing session".into()))?;
                let sub = params["subscription"].as_str().unwrap_or_default();
                let rec = self
                    .dispatcher
                    .bridge
                    .session_snapshot(sid)
                    .ok_or_else(|| Error::Config("missing session".into()))?;
                match method {
                    "organize" => {
                        if params["change"] == "archived"
                            && params["value"] == true
                            && !rec.queued_turns.is_empty()
                        {
                            return Err(Error::Config("session has queued turns".into()));
                        }
                        self.dispatcher
                            .bridge
                            .agent()
                            .organize(sid, &params, &rec.to_summary())
                            .await?
                    }
                    "stopTask" => {
                        let t = tasks::target(&rec.tasks, &params, true)?;
                        tasks::abort(self.dispatcher.bridge.agent().rpc(), sid, &t.id).await?;
                    }
                    "watchOutput" => {
                        let t = tasks::target(&rec.tasks, &params, false)?;
                        if sub.is_empty() {
                            return Err(Error::Config("missing subscription".into()));
                        }
                        let (tx, stop) = (self.events.clone(), self.stop.child_token());
                        let mut views = mirrors.lock();
                        let view = views
                            .get_mut(sid)
                            .ok_or_else(|| Error::Config("expired view".into()))?;
                        tasks::watch(
                            self.dispatcher.bridge.agent().rpc(),
                            tx,
                            stop.clone(),
                            json!({"session":sid,"task":t.id,"serial":view.serial,"subscription":sub}),
                        )?;
                        view.output = Some((sub.into(), stop.drop_guard()));
                    }
                    _ => {
                        if let Some(v) = mirrors.lock().get_mut(sid) {
                            if v.output.as_ref().is_some_and(|(id, _)| id == sub) {
                                v.output = None;
                            }
                        }
                    }
                }
                if matches!(method, "stopTask" | "organize") {
                    self.dispatcher.bridge.record_audit(&self.name, method, sid);
                }
                Ok(json!({"ok":true}))
            }
            "send" => self.handle_send_request(params).await,
            "keep" | "undo" => {
                let sid = params["session"]
                    .as_str()
                    .ok_or_else(|| Error::Config("missing session".into()))?;
                let targets: Vec<remote_protocol::ReviewTarget> =
                    serde_json::from_value(params["targets"].clone())?;
                let paths = targets.iter().map(|t| t.path.clone()).collect::<Vec<_>>();
                let summary = targets
                    .iter()
                    .map(|t| t.path.as_str())
                    .collect::<Vec<_>>()
                    .join(", ");
                let conflicts = self
                    .dispatcher
                    .bridge
                    .review_files(
                        sid,
                        targets,
                        method == "undo",
                        params["automatic_turn"].as_str(),
                    )
                    .await?;
                self.dispatcher
                    .bridge
                    .record_audit(&self.name, method, summary);
                let applied: Vec<_> = paths
                    .into_iter()
                    .filter(|p| !conflicts.contains(p))
                    .collect();
                Ok(json!({"applied":applied,"conflicts":conflicts}))
            }
            "openInIde" => {
                let ws = params
                    .get("workspace")
                    .and_then(Value::as_str)
                    .unwrap_or_default()
                    .to_owned();
                let path = params
                    .get("path")
                    .and_then(Value::as_str)
                    .map(str::to_owned);
                let mut allowed = self.dispatcher.bridge.allowed_workspaces();
                allowed.retain(|p| self.access.covers(std::slice::from_ref(p)));
                let summary = path.clone().unwrap_or_else(|| ws.clone());
                workspace::open_in_cursor_ide(allowed, ws, path).await?;
                let dev_name = self.name.clone();
                self.dispatcher
                    .bridge
                    .record_audit(&dev_name, "open_ide", summary);
                Ok(json!({ "ok": true }))
            }
            "launchCursor" => {
                workspace::launch_cursor_app().await?;
                let dev_name = self.name.clone();
                self.dispatcher
                    .bridge
                    .record_audit(&dev_name, "launch_cursor", "Cursor.app");
                Ok(json!({ "ok": true }))
            }
            "stop" => {
                let sid = params
                    .get("session")
                    .and_then(Value::as_str)
                    .unwrap_or_default();
                self.dispatcher
                    .bridge
                    .stop_turn(sid, params["turn_id"].as_str().unwrap_or_default())
                    .await?;
                Ok(json!({ "ok": true }))
            }
            "cancelQueued" => {
                let sid = params
                    .get("session")
                    .and_then(Value::as_str)
                    .unwrap_or_default();
                let turn_id = params
                    .get("turn_id")
                    .and_then(Value::as_str)
                    .unwrap_or_default();
                self.dispatcher.bridge.cancel_queued(sid, turn_id).await?;
                Ok(json!({ "ok": true }))
            }
            "answer" => {
                let sid = params
                    .get("session")
                    .and_then(Value::as_str)
                    .unwrap_or_default();
                let interaction_id = params
                    .get("interaction_id")
                    .and_then(Value::as_str)
                    .unwrap_or_default();
                let verdict: LinkVerdict =
                    serde_json::from_value(params.get("verdict").cloned().unwrap_or(Value::Null))?;
                let audit_action = match &verdict {
                    LinkVerdict::Approve => "approve",
                    LinkVerdict::Reject { .. } => "reject",
                    LinkVerdict::Answers { .. } => "answer",
                };
                self.dispatcher
                    .bridge
                    .answer_interaction(
                        sid,
                        interaction_id,
                        params["turn_id"].as_str().unwrap_or_default(),
                        verdict,
                    )
                    .await?;
                let dev_name = self.name.clone();
                self.dispatcher.bridge.record_audit(
                    &dev_name,
                    audit_action,
                    interaction_id.to_owned(),
                );
                Ok(json!({ "ok": true }))
            }
            _ => Err(Error::Config(format!("unknown method: {method}"))),
        }
    }

    async fn write_guard(&self, params: &Value) -> Result<tokio::sync::OwnedMutexGuard<()>> {
        let sid = params["session"].as_str().unwrap_or_default();
        let guard = self.dispatcher.writes.acquire(sid)?;
        if self.stop.is_cancelled()
            || self.away.load(Ordering::Acquire)
            || (!sid.is_empty() && !self.dispatcher.bridge.hydrated(sid))
            || !self.dispatcher.bridge.ready()
            || params["epoch"].as_u64() != Some(self.dispatcher.bridge.epoch())
        {
            return Err(Error::Config(
                "Cursor session expired. Refresh before acting.".into(),
            ));
        }
        Ok(guard)
    }

    fn receipt(&self, id: &str) -> Option<Value> {
        let v = self
            .dispatcher
            .receipts
            .lock()
            .iter()
            .find(|(d, op, _)| d == &self.controller && op == id)
            .map(|(_, _, v)| v.clone())?;
        if v["session_id"]
            .as_str()
            .is_some_and(|sid| !self.session_allowed(sid))
        {
            return None;
        }
        Some(v)
    }
    async fn handle_send_request(&self, params: Value) -> Result<Value> {
        let _guard = self.write_guard(&params).await?;
        let operation = params["operation"]
            .as_str()
            .filter(|id| uuid::Uuid::parse_str(id).is_ok())
            .ok_or_else(|| Error::Config("missing operation id".into()))?;
        if let Some(receipt) = self.receipt(operation) {
            if receipt["turn_id"].is_string() {
                return Ok(receipt);
            }
            return Err(Error::Config("result unknown".into()));
        }
        let client = params.get("client").and_then(Value::as_str);
        let text = params
            .get("text")
            .and_then(Value::as_str)
            .unwrap_or_default()
            .trim()
            .to_owned();
        let images: Vec<LinkImageAttachment> = params
            .get("images")
            .filter(|v| v.is_array())
            .and_then(|v| serde_json::from_value(v.clone()).ok())
            .unwrap_or_default();
        let references = params
            .get("references")
            .cloned()
            .map(serde_json::from_value::<Vec<workspace::PathReference>>)
            .transpose()?
            .unwrap_or_default();
        let text = if references.is_empty() {
            text
        } else {
            let mut allowed = self.dispatcher.bridge.allowed_workspaces();
            allowed.retain(|p| self.access.covers(std::slice::from_ref(p)));
            let roots = if let Some(sid) = params["session"].as_str() {
                self.dispatcher
                    .bridge
                    .session_snapshot(sid)
                    .ok_or_else(|| Error::Config("expired session".into()))?
                    .workspace_paths
            } else {
                vec![params["workspace"].as_str().unwrap_or_default().to_owned()]
            }
            .into_iter()
            .filter(|r| allowed.contains(r))
            .collect::<Vec<_>>();
            tokio::task::spawn_blocking(move || workspace::insert_paths(&text, &roots, references))
                .await
                .map_err(|e| Error::Store(e.to_string()))??
        };
        if text.is_empty() && images.is_empty() {
            return Err(Error::Config("message text cannot be empty".into()));
        }
        let model = params
            .get("model")
            .and_then(Value::as_str)
            .map(str::to_owned);
        let mode = params
            .get("mode")
            .and_then(Value::as_str)
            .map(str::to_owned);
        let model_params: Option<LinkModelParams> = params
            .get("model_params")
            .filter(|v| !v.is_null())
            .map(|v| serde_json::from_value(v.clone()))
            .transpose()
            .map_err(|_| Error::Config("invalid model parameters".into()))?;
        if model_params.is_some() && model.as_deref().is_none_or(|id| id.trim().is_empty()) {
            return Err(Error::Config("model parameters require a model".into()));
        }
        {
            let mut receipts = self.dispatcher.receipts.lock();
            if receipts
                .iter()
                .any(|(d, op, _)| d == &self.controller && op == operation)
            {
                return Err(Error::Config("operation in progress".into()));
            }
            if receipts.len() >= 512 {
                receipts.pop_front();
            }
            receipts.push_back((
                self.controller.clone(),
                operation.into(),
                json!({"unknown":true}),
            ));
        }
        let sid = match params.get("session").and_then(Value::as_str) {
            Some(s) if !s.is_empty() => s.to_owned(),
            _ => {
                let ws = params
                    .get("workspace")
                    .and_then(Value::as_str)
                    .map(str::to_owned);
                self.dispatcher.bridge.create_session(client, ws).await?
            }
        };
        self.authorize("send", &params)?;
        if !self.session_allowed(&sid) {
            return Err(Error::Config("remote request not authorized".into()));
        }
        validate_view(&self.mirrors, "send", &params)?;
        let turn_id = self
            .dispatcher
            .bridge
            .send_message(
                client,
                &sid,
                &text,
                mode,
                model,
                model_params,
                &images,
                operation,
            )
            .await?;
        let dev_name = self.name.clone();
        let summary = if text.is_empty() {
            format!("{} image(s)", images.len())
        } else {
            text.chars().take(48).collect()
        };
        self.dispatcher
            .bridge
            .record_audit(&dev_name, "send", summary);
        let result = json!({ "session_id": sid, "turn_id": turn_id });
        if let Some((_, _, v)) = self
            .dispatcher
            .receipts
            .lock()
            .iter_mut()
            .find(|(d, id, _)| d == &self.controller && id == operation)
        {
            *v = result.clone();
        }
        Ok(result)
    }

    async fn handle_bulk_request(
        &self,
        mirrors: &Views,
        id: u64,
        method: &str,
        params: Value,
    ) -> RpcMessage {
        if let Err(err) = validate_view(mirrors, method, &params) {
            return result_to_rpc(id, Err(err));
        }
        if method == "skills" {
            let outcome = self
                .dispatcher
                .bridge
                .list_skills(params["client"].as_str(), &self.access)
                .await
                .map(|skills| json!({"skills":skills}));
            return result_to_rpc(id, outcome);
        }
        if method == "history" {
            let sid = params["session"].as_str().unwrap_or_default();
            let before = params["before"].as_u64().unwrap_or_default() as usize;
            return result_to_rpc(id, self.dispatcher.bridge.history_page(sid, before).await);
        }
        if method == "sendWithImages" {
            let outcome = self.handle_send_request(params).await;
            return result_to_rpc(id, outcome);
        }
        let mut allowed = self.dispatcher.bridge.allowed_workspaces();
        allowed.retain(|p| self.access.covers(std::slice::from_ref(p)));
        let ws = params
            .get("workspace")
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_owned();
        let path = params
            .get("path")
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_owned();
        let outcome: Result<Value> = match method {
            "files" => workspace::list_files(allowed, ws, path)
                .await
                .map(|entries| json!({ "entries": entries })),
            "read" => workspace::read_text_file(allowed, ws, path)
                .await
                .and_then(|file| Ok(serde_json::to_value(file)?)),
            "image" => workspace::read_image_file(allowed, ws, path)
                .await
                .and_then(|img| Ok(serde_json::to_value(img)?)),
            "diff" => {
                let file_path = (!path.is_empty()).then_some(path);
                workspace::git_diff(allowed, ws, file_path)
                    .await
                    .and_then(|diff| Ok(serde_json::to_value(diff)?))
            }
            "searchFiles" => {
                let query = params
                    .get("query")
                    .and_then(Value::as_str)
                    .unwrap_or_default()
                    .to_owned();
                workspace::search_files(allowed, ws, query)
                    .await
                    .map(|entries| json!({ "entries": entries }))
            }
            _ => Err(Error::Config(format!("unknown bulk method: {method}"))),
        };
        result_to_rpc(id, outcome)
    }
}
fn result_to_rpc(id: u64, outcome: Result<Value>) -> RpcMessage {
    match outcome {
        Ok(value) => RpcMessage::Response {
            id,
            r: Some(value),
            e: None,
        },
        Err(error) => RpcMessage::Response {
            id,
            r: None,
            e: Some(RpcError {
                code: "error".into(),
                message: error.to_string(),
            }),
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn browser_serial_never_reopens_retired_views() {
        let mut serial = 0;
        assert!(accept_serial(&mut serial, 0).is_err());
        accept_serial(&mut serial, 3).unwrap();
        for old in [2, 3, 1 << 53] {
            assert!(accept_serial(&mut serial, old).is_err());
        }
        accept_serial(&mut serial, 4).unwrap();
    }

    #[test]
    fn control_and_bulk_require_the_same_live_view() {
        let views = Views::default();
        let (mirror, _) = SessionMirrorHost::open(
            "A".into(),
            &[],
            remote_protocol::LinkSessionState::Idle,
            None,
            vec![],
            None,
            None,
            vec![],
            vec![],
            None,
            None,
        );
        views.lock().insert(
            "A".into(),
            SessionView {
                mirror,
                output: None,
                serial: 8,
                hydrated: true,
                window: None,
            },
        );
        let now = json!({"session":"A","serial":8});
        let stale = json!({"session":"A","serial":7});
        for method in ["answer", "undo", "send", "sendWithImages", "history"] {
            assert!(validate_view(&views, method, &now).is_ok());
            assert!(validate_view(&views, method, &stale).is_err());
            assert!(validate_view(&views, method, &json!({"session":"B","serial":8})).is_err());
        }
        views.lock().get_mut("A").unwrap().hydrated = false;
        assert!(validate_view(&views, "sendWithImages", &now).is_err());
        views.lock().clear();
        assert!(validate_view(&views, "history", &now).is_err());
        assert!(validate_view(&views, "sendWithImages", &json!({"session":null})).is_ok());
    }
}
