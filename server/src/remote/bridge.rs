//! Coordinates Cursor remote-host sessions, workspaces, and model catalogs into the
//! transport-agnostic `remote-link` protocol model.
use std::sync::atomic::{AtomicU64, Ordering};
use std::{
    collections::{BTreeMap, BTreeSet, VecDeque},
    path::{Path, PathBuf},
    sync::Arc,
};

use base64::{engine::general_purpose::STANDARD, Engine};
use control_api::HarnessClient;
use futures_util::StreamExt;
use parking_lot::RwLock;
use remote_protocol::{
    LinkChoiceOption, LinkClientStatus, LinkContextUsage, LinkFileChange, LinkImageAttachment,
    LinkImagePreview, LinkInteractionOption, LinkInteractionQuestion, LinkModelOption,
    LinkModelParams, LinkPendingInteraction, LinkQuestionAnswer, LinkQueuedTurn, LinkSessionItem,
    LinkSessionState, LinkSessionSummary, LinkSkill, LinkStateSnapshot, LinkVerdict, LinkWorkspace,
};
use tokio::sync::{broadcast, watch};
use tokio_util::sync::CancellationToken;

use crate::{
    cursor::{
        protocol::proto::agent::v1 as pb,
        remote_host::{
            hydrate_conversation_state, map_turn_outcome, parse_agent_mode, session_model,
            set_session_mode_override, timestamp_to_ms, CursorPendingInteraction,
            CursorQuestionAnswer, CursorRemoteAdapter, CursorSessionEventUpdate, CursorVerdict,
            HydratedFileState, RemoteHostRpc,
        },
        services::model_catalog,
    },
    plugin::PluginRegistry,
    storage::Store,
    Error, Result,
};

use super::{
    changes, is_remote_client_supported,
    metrics::{fetch_latest_conversation_metrics, fetch_turn_metrics_by_request_id},
    notify::{NotifyKind, RemoteNotifier},
    parse_remote_client_id, remote_client_label, remote_client_wire_id,
};

#[derive(Clone, Debug)]
pub struct RemoteAuditEntry {
    pub timestamp_ms: i64,
    pub device_name: String,
    pub action: String,
    pub summary: String,
}

#[derive(Clone, Debug)]
pub struct SessionRecord {
    pub session_id: String,
    pub workspace_paths: Vec<String>,
    pub pinned: bool,
    pub archived: bool,
    pub tasks: Vec<remote_protocol::LinkTask>,
    pub title: String,
    pub state: LinkSessionState,
    pub active_turn_id: Option<String>,
    pub updated_at_ms: i64,
    pub items: Vec<LinkSessionItem>,
    pub older: Arc<[Vec<u8>]>,
    pub pending_raw: BTreeMap<String, CursorPendingInteraction>,
    pub last_event_id: u64,
    pub hydrated: bool,
    pub model_id: Option<String>,
    pub model_params: Option<LinkModelParams>,
    pub last_outcome: Option<String>,
    last_settlement: Option<(String, bool)>,
    pub preview: Option<String>,
    pub context_usage: Option<LinkContextUsage>,
    pub mode: Option<String>,
    pub file_states: BTreeMap<String, HydratedFileState>,
    pub accepted_digests: BTreeMap<String, [u8; 32]>,
    pub file_changes: Vec<LinkFileChange>,
    pub queued_turns: Vec<LinkQueuedTurn>,
    pub dirty_edits_in_turn: bool,
    /// True after `create_session` until the first message materializes the session in Cursor
    /// so `SendAction` triggers Cursor's atomic `materialize()` + `firstMessage()` auto-naming.
    pub pending_create: bool,
    /// Recently sent mobile image previews awaiting Cursor's `UserMessageAppended` echo.
    pub pending_sent_images: VecDeque<Vec<LinkImagePreview>>,
}

impl SessionRecord {
    fn completed_turn(&self) -> Option<&str> {
        self.last_settlement
            .as_ref()
            .and_then(|(id, ok)| ok.then_some(id.as_str()))
    }

    pub(super) fn to_summary(&self) -> LinkSessionSummary {
        LinkSessionSummary {
            hydrated: self.hydrated,
            session_id: self.session_id.clone(),
            client: "cursor".into(),
            workspace_path: self.workspace_paths.first().cloned(),
            workspace_paths: self.workspace_paths.clone(),
            pinned: self.pinned,
            archived: self.archived,
            tasks: self.tasks.clone(),
            title: self.title.clone(),
            state: self.state,
            updated_at_ms: self.updated_at_ms,
            pending_approvals: self.pending_raw.len(),
            model_id: self.model_id.clone(),
            model_params: self.model_params.clone(),
            last_outcome: self.last_outcome.clone(),
            completed_turn_id: self.completed_turn().map(str::to_owned),
            preview: self.preview.clone(),
        }
    }

    pub fn pending_interactions(&self) -> Vec<LinkPendingInteraction> {
        self.pending_raw.values().map(map_interaction).collect()
    }
}

#[derive(Clone)]
pub struct CursorRemoteBridge {
    store: Store,
    plugins: PluginRegistry,
    adapter: CursorRemoteAdapter,
    notifier: RemoteNotifier,
    desktop_name: Arc<RwLock<String>>,
    desktop_id: Arc<RwLock<String>>,
    /// Sessions indexed by `session_id`.
    sessions: Arc<RwLock<BTreeMap<String, SessionRecord>>>,
    /// Open workspace roots reported by Cursor sessions.
    workspaces: Arc<RwLock<BTreeSet<String>>>,
    /// Active `AttachSession` watcher cancellation tokens per session.
    attached: Arc<RwLock<BTreeMap<String, CancellationToken>>>,
    readers: Arc<RwLock<BTreeMap<String, usize>>>,
    epoch: Arc<AtomicU64>,
    last_disconnect_ms: Arc<AtomicU64>,
    review_lock: Arc<tokio::sync::Mutex<()>>,
    /// Broadcasts whenever the workspace/session list changes.
    state_tx: broadcast::Sender<()>,
    /// Broadcasts `session_id` whenever a session's items/state/interactions change.
    session_tx: broadcast::Sender<String>,
    /// Tracks whether at least one mobile client is foregrounded (not away).
    active_phones: Arc<RwLock<BTreeSet<String>>>,
    /// Clients currently exposed to paired mobile devices by CR BYOK Desktop.
    exposed_clients: Arc<RwLock<Vec<HarnessClient>>>,
    /// Persisted Keep digests keyed by `session_id -> (rel_path -> sha256)`.
    persisted_accepted: Arc<RwLock<AcceptedDigests>>,
    /// Path to persisted Keep state JSON file (`<data_dir>/remote_accepted_changes.json`).
    accepted_store_path: Option<PathBuf>,
    /// Ring buffer of recent remote phone actions for desktop audit visibility.
    audit_log: Arc<RwLock<VecDeque<RemoteAuditEntry>>>,
}

impl CursorRemoteBridge {
    pub fn new(
        store: Store,
        plugins: PluginRegistry,
        rpc: RemoteHostRpc,
        notifier: RemoteNotifier,
        exposed_clients: Vec<HarnessClient>,
    ) -> Self {
        let (state_tx, _) = broadcast::channel(64);
        let (session_tx, _) = broadcast::channel(256);
        let accepted_store_path = crate::config::managed_data_dir()
            .ok()
            .map(|dir| dir.join("remote_accepted_changes.json"));
        let loaded_accepted = accepted_store_path
            .as_deref()
            .map(load_persisted_accepted)
            .unwrap_or_default();
        Self {
            store,
            plugins,
            adapter: CursorRemoteAdapter::new(rpc),
            notifier,
            desktop_name: Arc::new(RwLock::new(
                crate::storage::RemoteControlSettings::default().device_name,
            )),
            desktop_id: Arc::new(RwLock::new(String::new())),
            sessions: Arc::new(RwLock::new(BTreeMap::new())),
            workspaces: Arc::new(RwLock::new(BTreeSet::new())),
            attached: Arc::new(RwLock::new(BTreeMap::new())),
            readers: Default::default(),
            epoch: Default::default(),
            last_disconnect_ms: Default::default(),
            review_lock: Default::default(),
            state_tx,
            session_tx,
            active_phones: Default::default(),
            exposed_clients: Arc::new(RwLock::new(HarnessClient::normalize(&exposed_clients))),
            persisted_accepted: Arc::new(RwLock::new(loaded_accepted)),
            accepted_store_path,
            audit_log: Arc::new(RwLock::new(VecDeque::with_capacity(32))),
        }
    }

    pub fn record_audit(&self, device_name: &str, action: &str, summary: impl Into<String>) {
        let mut log = self.audit_log.write();
        if log.len() >= 30 {
            log.pop_back();
        }
        log.push_front(RemoteAuditEntry {
            timestamp_ms: crate::storage::now_ms(),
            device_name: device_name.to_owned(),
            action: action.to_owned(),
            summary: summary.into(),
        });
    }

    pub fn recent_audit(&self) -> Vec<RemoteAuditEntry> {
        self.audit_log.read().iter().cloned().collect()
    }

    async fn save_accepted_for_session(
        &self,
        session_id: &str,
        digests: &BTreeMap<String, [u8; 32]>,
    ) -> Result<()> {
        let snapshot = {
            let mut map = self.persisted_accepted.write();
            if digests.is_empty() {
                map.remove(session_id);
            } else {
                map.insert(session_id.to_owned(), digests.clone());
            }
            map.clone()
        };
        if let Some(path) = self.accepted_store_path.clone() {
            tokio::task::spawn_blocking(move || save_persisted_accepted(&path, &snapshot))
                .await
                .map_err(|e| Error::Store(e.to_string()))??;
        }
        Ok(())
    }

    pub fn set_exposed_clients(&self, clients: Vec<HarnessClient>) {
        *self.exposed_clients.write() = HarnessClient::normalize(&clients);
        let _ = self.state_tx.send(());
    }

    pub fn is_client_exposed(&self, client: HarnessClient) -> bool {
        is_remote_client_supported(client) && self.exposed_clients.read().contains(&client)
    }

    pub fn ensure_client_available(&self, requested: Option<&str>) -> Result<HarnessClient> {
        let client = match requested.map(str::trim).filter(|s| !s.is_empty()) {
            Some(raw) => parse_remote_client_id(raw)
                .ok_or_else(|| Error::Config(format!("unknown remote client: {raw}")))?,
            None => HarnessClient::Cursor,
        };
        if !is_remote_client_supported(client) {
            return Err(Error::Config(format!(
                "{} remote control is not supported yet",
                remote_client_label(client)
            )));
        }
        if !self.exposed_clients.read().contains(&client) {
            return Err(Error::Config(format!(
                "{} is not exposed on desktop; enable it in CR BYOK → Mobile Remote",
                remote_client_label(client)
            )));
        }
        Ok(client)
    }

    pub fn set_desktop_identity(&self, device_id: String, name: String) {
        *self.desktop_id.write() = device_id;
        *self.desktop_name.write() = name;
    }

    pub fn set_active_phones(&self, active: BTreeSet<String>) {
        *self.active_phones.write() = active;
    }

    pub fn epoch(&self) -> u64 {
        self.epoch.load(Ordering::Acquire)
    }
    pub fn ready(&self) -> bool {
        self.is_client_exposed(HarnessClient::Cursor)
            && self.is_cursor_connected()
            && !self.epoch().is_multiple_of(2)
    }

    pub fn is_cursor_connected(&self) -> bool {
        self.adapter.is_connected()
    }

    pub fn subscribe_state(&self) -> broadcast::Receiver<()> {
        self.state_tx.subscribe()
    }

    pub fn subscribe_session(&self) -> broadcast::Receiver<String> {
        self.session_tx.subscribe()
    }

    pub fn allowed_workspaces(&self) -> Vec<String> {
        if !self.is_client_exposed(HarnessClient::Cursor) {
            return Vec::new();
        }
        self.workspaces.read().iter().cloned().collect()
    }

    pub fn hydrated(&self, sid: &str) -> bool {
        self.sessions.read().get(sid).is_some_and(|r| r.hydrated)
    }

    pub fn session_snapshot(&self, session_id: &str) -> Option<SessionRecord> {
        self.sessions.read().get(session_id).cloned()
    }

    pub async fn history_page(&self, sid: &str, before: usize) -> Result<serde_json::Value> {
        let older = self
            .sessions
            .read()
            .get(sid)
            .filter(|r| r.hydrated)
            .map(|r| r.older.clone())
            .ok_or_else(|| Error::Config("expired session".into()))?;
        let start = before.saturating_sub(12);
        let turns = older
            .get(start..before)
            .ok_or_else(|| Error::Config("resync".into()))?;
        let state = pb::ConversationStateStructure {
            turns: turns.to_vec(),
            ..Default::default()
        };
        let page = hydrate_conversation_state(&self.adapter, sid, &state).await?;
        let items = page
            .items
            .into_iter()
            .map(|i| {
                let mut item = i.item;
                match &mut item {
                    LinkSessionItem::Assistant { id, .. }
                    | LinkSessionItem::User { id, .. }
                    | LinkSessionItem::Thinking { id, .. }
                    | LinkSessionItem::Tool { id, .. }
                    | LinkSessionItem::Notice { id, .. } => *id = format!("page-{before}-{id}"),
                }
                item
            })
            .collect::<Vec<_>>();
        Ok(serde_json::json!({"items":items,"before":start}))
    }

    /// Spawns background session-watching loop tied to `stop`.
    pub fn spawn_watcher(&self, stop: CancellationToken) {
        let bridge = self.clone();
        tokio::spawn(async move {
            let mut connected_rx: watch::Receiver<Option<u64>> =
                bridge.adapter.rpc().subscribe_connected();
            loop {
                if stop.is_cancelled() {
                    break;
                }
                if connected_rx.borrow().is_some() {
                    bridge.watch_once(&stop).await;
                }
                let _ = bridge.state_tx.send(());
                tokio::select! {
                    _ = stop.cancelled() => break,
                    changed = connected_rx.changed() => {
                        if changed.is_err() {
                            break;
                        }
                    }
                    _ = tokio::time::sleep(std::time::Duration::from_secs(2)) => {}
                }
            }
        });
    }

    async fn refresh_workspaces(&self) {
        if let Ok(paths) = self.adapter.list_workspaces().await {
            let mut guard = self.workspaces.write();
            for path in paths {
                guard.insert(path);
            }
        }
        if let Ok(sessions) = self.adapter.list_sessions().await {
            let mut guard = self.workspaces.write();
            for s in sessions {
                for path in s.workspace_paths {
                    guard.insert(path);
                }
            }
        }
    }

    async fn watch_once(&self, stop: &CancellationToken) {
        self.workspaces.write().clear();
        let _ = self.state_tx.send(());
        let Ok(mut stream) = self.adapter.watch_sessions() else {
            return;
        };
        let workspaces = self.refresh_workspaces();
        tokio::pin!(workspaces);
        let mut refreshed = false;
        let deadline = tokio::time::sleep(std::time::Duration::from_secs(20));
        tokio::pin!(deadline);
        loop {
            tokio::select! {
                _ = stop.cancelled() => break,
                _ = &mut deadline, if self.epoch().is_multiple_of(2)=>break,
                _ = &mut workspaces, if !refreshed=>{refreshed=true;let _=self.state_tx.send(());}
                next = stream.next() => {
                    let Some(item) = next else { break };
                    let Ok(event) = item else { break };
                    self.apply_watch_event(event);
                }
            }
        }
        if !self.epoch().is_multiple_of(2) {
            self.epoch.fetch_add(1, Ordering::AcqRel);
        }
        self.last_disconnect_ms
            .store(crate::storage::now_ms() as u64, Ordering::Release);
        for rec in self.sessions.write().values_mut() {
            rec.tasks.clear();
            rec.hydrated = false;
            rec.last_settlement = None;
            rec.pending_raw.clear();
            rec.last_event_id = 0;
            rec.active_turn_id = None;
            rec.file_changes.clear();
            rec.queued_turns.clear();
        }
        // Detach active per-session streams when Cursor disconnects.
        let tokens: Vec<CancellationToken> = std::mem::take(&mut *self.attached.write())
            .into_values()
            .collect();
        for tok in tokens {
            tok.cancel();
        }
    }

    fn apply_watch_event(&self, event: pb::WatchAgentHostSessionsEvent) {
        use pb::watch_agent_host_sessions_event::Event;
        let now = crate::storage::now_ms();
        let mut discovered_workspaces = Vec::new();
        let mut sessions = self.sessions.write();
        match event.event {
            Some(Event::Snapshot(snap)) => {
                let mut next = BTreeMap::new();
                for s in snap.sessions {
                    let mapped = map_session_state(s.status);
                    let ws_paths = extract_workspace_paths(&s);
                    let (model_id, model_params) = session_model(&s);
                    let marks = s.marks.unwrap_or_default();
                    discovered_workspaces.extend(ws_paths.iter().cloned());
                    let session_title = clean_opt(s.title.as_deref());
                    let running_turn_id = clean_opt(s.running_turn_id.as_deref());
                    let last_outcome = map_turn_outcome(s.last_turn_outcome);
                    let proto_updated = timestamp_to_ms(s.updated_at.as_ref())
                        .or_else(|| timestamp_to_ms(s.created_at.as_ref()));
                    let existing = sessions.remove(&s.session_id);
                    let mut record = existing.unwrap_or_else(|| SessionRecord {
                        session_id: s.session_id.clone(),
                        workspace_paths: vec![],
                        pinned: false,
                        archived: false,
                        tasks: vec![],
                        title: session_title
                            .clone()
                            .unwrap_or_else(|| format!("Cursor · {}", short_id(&s.session_id))),
                        state: mapped,
                        active_turn_id: running_turn_id.clone(),
                        updated_at_ms: proto_updated.unwrap_or(now),
                        items: Vec::new(),
                        pending_raw: BTreeMap::new(),
                        older: Default::default(),
                        last_event_id: 0,
                        hydrated: false,
                        model_id: None,
                        model_params: None,
                        last_outcome: last_outcome.clone(),
                        last_settlement: None,
                        preview: None,
                        context_usage: None,
                        mode: None,
                        file_states: BTreeMap::new(),
                        accepted_digests: self
                            .persisted_accepted
                            .read()
                            .get(&s.session_id)
                            .cloned()
                            .unwrap_or_default(),
                        file_changes: Vec::new(),
                        queued_turns: Vec::new(),
                        dirty_edits_in_turn: false,
                        pending_create: false,
                        pending_sent_images: VecDeque::new(),
                    });
                    record.state = mapped;
                    record.pending_create = false;
                    if let Some(ts) = proto_updated {
                        record.updated_at_ms = ts;
                    }
                    record.workspace_paths = ws_paths;
                    record.pinned = marks.pinned_at_ms.is_some();
                    record.archived = marks.is_archived;
                    if let Some(title) = session_title {
                        record.title = title;
                    }
                    record.active_turn_id = running_turn_id;
                    if model_id.is_some() {
                        record.model_id = model_id;
                        record.model_params = model_params;
                    }
                    if last_outcome.is_some() {
                        record.last_outcome = last_outcome;
                    }
                    next.insert(s.session_id, record);
                }
                for (sid, rec) in sessions.iter() {
                    if rec.pending_create && !next.contains_key(sid) {
                        next.insert(sid.clone(), rec.clone());
                    }
                }
                *sessions = next;
                if self.epoch().is_multiple_of(2) {
                    self.epoch.fetch_add(1, Ordering::AcqRel);
                }
            }
            Some(Event::Added(added)) => {
                if let Some(s) = added.session {
                    let mapped = map_session_state(s.status);
                    let ws_paths = extract_workspace_paths(&s);
                    let (model_id, model_params) = session_model(&s);
                    let marks = s.marks.unwrap_or_default();
                    discovered_workspaces.extend(ws_paths.iter().cloned());
                    let session_title = clean_opt(s.title.as_deref());
                    let running_turn_id = clean_opt(s.running_turn_id.as_deref());
                    let last_outcome = map_turn_outcome(s.last_turn_outcome);
                    let proto_updated = timestamp_to_ms(s.updated_at.as_ref())
                        .or_else(|| timestamp_to_ms(s.created_at.as_ref()));
                    let entry =
                        sessions
                            .entry(s.session_id.clone())
                            .or_insert_with(|| SessionRecord {
                                session_id: s.session_id.clone(),
                                workspace_paths: vec![],
                                pinned: false,
                                archived: false,
                                tasks: vec![],
                                title: session_title.clone().unwrap_or_else(|| {
                                    format!("Cursor · {}", short_id(&s.session_id))
                                }),
                                state: mapped,
                                active_turn_id: running_turn_id.clone(),
                                updated_at_ms: proto_updated.unwrap_or(now),
                                items: Vec::new(),
                                pending_raw: BTreeMap::new(),
                                older: Default::default(),
                                last_event_id: 0,
                                hydrated: false,
                                model_id: None,
                                model_params: None,
                                last_outcome: last_outcome.clone(),
                                last_settlement: None,
                                preview: None,
                                context_usage: None,
                                mode: None,
                                file_states: BTreeMap::new(),
                                accepted_digests: self
                                    .persisted_accepted
                                    .read()
                                    .get(&s.session_id)
                                    .cloned()
                                    .unwrap_or_default(),
                                file_changes: Vec::new(),
                                queued_turns: Vec::new(),
                                dirty_edits_in_turn: false,
                                pending_create: false,
                                pending_sent_images: VecDeque::new(),
                            });
                    entry.pending_create = false;
                    entry.state = mapped;
                    entry.workspace_paths = ws_paths;
                    entry.pinned = marks.pinned_at_ms.is_some();
                    entry.archived = marks.is_archived;
                    if let Some(title) = session_title {
                        entry.title = title;
                    }
                    if mapped == LinkSessionState::Idle || running_turn_id.is_some() {
                        entry.active_turn_id = running_turn_id;
                    }
                    if mapped == LinkSessionState::Idle {
                        entry.pending_raw.clear();
                    }
                    if model_id.is_some() {
                        entry.model_id = model_id;
                        entry.model_params = model_params;
                    }
                    if last_outcome.is_some() {
                        entry.last_outcome = last_outcome;
                    }
                }
            }
            Some(Event::Updated(updated)) => {
                if let Some(s) = updated.session {
                    let mapped = map_session_state(s.status);
                    let ws_paths = extract_workspace_paths(&s);
                    let (model_id, model_params) = session_model(&s);
                    let marks = s.marks.unwrap_or_default();
                    discovered_workspaces.extend(ws_paths.iter().cloned());
                    let session_title = clean_opt(s.title.as_deref());
                    let running_turn_id = clean_opt(s.running_turn_id.as_deref());
                    let last_outcome = map_turn_outcome(s.last_turn_outcome);
                    let proto_updated = timestamp_to_ms(s.updated_at.as_ref())
                        .or_else(|| timestamp_to_ms(s.created_at.as_ref()));
                    let prev_state = sessions.get(&s.session_id).map(|r| r.state);
                    let prev_turn = sessions
                        .get(&s.session_id)
                        .and_then(|r| r.active_turn_id.clone());
                    let entry =
                        sessions
                            .entry(s.session_id.clone())
                            .or_insert_with(|| SessionRecord {
                                session_id: s.session_id.clone(),
                                workspace_paths: vec![],
                                pinned: false,
                                archived: false,
                                tasks: vec![],
                                title: session_title.clone().unwrap_or_else(|| {
                                    format!("Cursor · {}", short_id(&s.session_id))
                                }),
                                state: mapped,
                                active_turn_id: running_turn_id.clone(),
                                updated_at_ms: proto_updated.unwrap_or(now),
                                items: Vec::new(),
                                pending_raw: BTreeMap::new(),
                                older: Default::default(),
                                last_event_id: 0,
                                hydrated: false,
                                model_id: None,
                                model_params: None,
                                last_outcome: last_outcome.clone(),
                                last_settlement: None,
                                preview: None,
                                context_usage: None,
                                mode: None,
                                file_states: BTreeMap::new(),
                                accepted_digests: self
                                    .persisted_accepted
                                    .read()
                                    .get(&s.session_id)
                                    .cloned()
                                    .unwrap_or_default(),
                                file_changes: Vec::new(),
                                queued_turns: Vec::new(),
                                dirty_edits_in_turn: false,
                                pending_create: false,
                                pending_sent_images: VecDeque::new(),
                            });
                    entry.state = mapped;
                    entry.pending_create = false;
                    entry.updated_at_ms = proto_updated.unwrap_or(now);
                    entry.workspace_paths = ws_paths;
                    entry.pinned = marks.pinned_at_ms.is_some();
                    entry.archived = marks.is_archived;
                    if let Some(title) = session_title {
                        entry.title = title;
                    }
                    if mapped == LinkSessionState::Idle || running_turn_id.is_some() {
                        entry.active_turn_id = running_turn_id;
                    }
                    if mapped == LinkSessionState::Idle {
                        entry.pending_raw.clear();
                    }
                    if model_id.is_some() {
                        entry.model_id = model_id;
                        entry.model_params = model_params;
                    }
                    if last_outcome.is_some() {
                        entry.last_outcome = last_outcome;
                    }
                    let sid = s.session_id.clone();
                    let title = entry.title.clone();
                    let should_reattach = entry.hydrated && mapped == LinkSessionState::Running;
                    drop(sessions);
                    if !discovered_workspaces.is_empty() {
                        let mut ws_guard = self.workspaces.write();
                        for path in discovered_workspaces {
                            ws_guard.insert(path);
                        }
                    }
                    if should_reattach {
                        self.ensure_attached(&sid);
                    }
                    if mapped == LinkSessionState::AwaitingInput && prev_state != Some(mapped) {
                        self.ensure_attached(&sid);
                        // Give the attached stream time to supply the interaction ID.
                        let bridge = self.clone();
                        let waiting = sid.clone();
                        tokio::spawn(async move {
                            tokio::time::sleep(std::time::Duration::from_secs(2)).await;
                            let fallback = bridge.sessions.read().get(&waiting).is_some_and(|s| {
                                s.state == LinkSessionState::AwaitingInput
                                    && s.pending_raw.is_empty()
                            });
                            if fallback && bridge.ready() {
                                bridge.notify(
                                    &waiting,
                                    &title,
                                    NotifyKind::NeedsInput,
                                    &now.to_string(),
                                    None,
                                );
                            }
                        });
                    } else if mapped == LinkSessionState::Idle
                        && prev_state == Some(LinkSessionState::Running)
                    {
                        self.notify(
                            &sid,
                            &title,
                            NotifyKind::TurnDone,
                            &prev_turn.unwrap_or_else(|| now.to_string()),
                            None,
                        );
                    }
                    let _ = self.session_tx.send(sid);
                    let _ = self.state_tx.send(());
                    return;
                }
            }
            Some(Event::Deleted(deleted)) => {
                sessions.remove(&deleted.session_id);
                if let Some(tok) = self.attached.write().remove(&deleted.session_id) {
                    tok.cancel();
                }
            }
            None => {}
        }
        drop(sessions);
        if !discovered_workspaces.is_empty() {
            let mut ws_guard = self.workspaces.write();
            for path in discovered_workspaces {
                ws_guard.insert(path);
            }
        }
        let _ = self.state_tx.send(());
    }

    fn notify(
        &self,
        session_id: &str,
        title: &str,
        kind: NotifyKind,
        event_key: &str,
        interaction: Option<String>,
    ) {
        let body = match kind {
            NotifyKind::NeedsInput => "Waiting for approval in Cursor",
            NotifyKind::TurnDone => "Cursor finished the current turn",
        };
        let event_key = event_key.to_owned();
        let notifier = self.notifier.clone();
        let desktop_name = self.desktop_name.read().clone();
        let desktop_id = self.desktop_id.read().clone();
        let sid = session_id.to_owned();
        let active = self.active_phones.read().clone();
        let title_str = format!("{desktop_name} · {title}");
        let body_str = body.to_owned();
        tokio::spawn(async move {
            notifier
                .notify_event(
                    &desktop_name,
                    &desktop_id,
                    &sid,
                    kind,
                    &title_str,
                    &body_str,
                    &active,
                    &event_key,
                    interaction.as_deref(),
                )
                .await;
        });
    }

    pub fn subscribe(&self, sid: &str) {
        *self.readers.write().entry(sid.to_string()).or_default() += 1;
        self.ensure_attached(sid);
    }

    pub fn unsubscribe(&self, sid: &str) {
        let mut readers = self.readers.write();
        if let Some(count) = readers.get_mut(sid) {
            *count -= 1;
            if *count == 0 {
                readers.remove(sid);
            }
        }
        drop(readers);
        self.release_idle(sid);
    }

    fn release_idle(&self, sid: &str) {
        let readers = self.readers.read();
        if readers.contains_key(sid) {
            return;
        }
        let mut sessions = self.sessions.write();
        if let Some(rec) = sessions.get_mut(sid) {
            if rec.state != LinkSessionState::Idle
                || !rec.queued_turns.is_empty()
                || !rec.tasks.is_empty()
            {
                return;
            }
            rec.tasks.clear();
            rec.hydrated = false;
            rec.last_settlement = None;
            rec.last_event_id = 0;
            rec.file_states.clear();
            rec.file_changes.clear();
            rec.items.clear();
            rec.older = Default::default();
            let _ = self.state_tx.send(());
        }
        if let Some(tok) = self.attached.write().remove(sid) {
            tok.cancel();
        }
    }

    pub fn ensure_attached(&self, session_id: &str) {
        let mut attached = self.attached.write();
        if attached.contains_key(session_id) {
            return;
        }
        let token = CancellationToken::new();
        attached.insert(session_id.to_owned(), token.clone());
        drop(attached);

        let bridge = self.clone();
        let sid = session_id.to_owned();
        tokio::spawn(async move {
            // Only pass `last_event_id` when already hydrated; passing `None` triggers Cursor's
            // initial `conversation_state` snapshot containing historical turn blob IDs.
            let last_id = bridge
                .sessions
                .read()
                .get(&sid)
                .filter(|r| r.hydrated && r.last_event_id > 0)
                .map(|r| r.last_event_id);
            let Ok(mut stream) = bridge.adapter.attach_session(&sid, last_id) else {
                let mut guard = bridge.attached.write();
                if !token.is_cancelled() {
                    guard.remove(&sid);
                }
                return;
            };
            let mut work = bridge.adapter.watch_tasks(&sid).ok();
            let mut interactions = bridge.adapter.watch_interactions(&sid).ok();
            let mut retry = tokio::time::interval(std::time::Duration::from_secs(3));
            retry.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
            retry.tick().await;
            let mut previous = last_id;
            loop {
                tokio::select! {
                    biased;
                    _ = token.cancelled() => break,
                    _=retry.tick(),if work.is_none() || interactions.is_none()=>{
                        if work.is_none() { work=bridge.adapter.watch_tasks(&sid).ok(); }
                        if interactions.is_none() { interactions=bridge.adapter.watch_interactions(&sid).ok(); }
                    }
                    event=async{work.as_mut().unwrap().next().await},if work.is_some()=>{
                        if let Some(Ok(tasks))=event{
                            bridge.sync_tasks(&sid,tasks);
                        }else{
                            work=None;
                            bridge.sync_tasks(&sid,vec![]);
                        }
                    }
                    event=async{interactions.as_mut().unwrap().next().await},if interactions.is_some()=>{
                        if let Some(Ok(pending))=event{
                            bridge.sync_interactions(&sid,pending);
                        } else {interactions=None;}
                    }
                    next = stream.next() => {
                        let Some(Ok((event_id, update))) = next else { break };
                        if event_id!=0{
                            if !matches!(update,Some(CursorSessionEventUpdate::ConversationState(_))) &&
                                previous.is_some_and(|p|event_id>p.saturating_add(1)){break;}
                            previous=Some(event_id);
                        }
                        if let Some(update) = update {
                            tokio::select!{
                                biased;
                                _=token.cancelled()=>break,
                                _=bridge.handle_session_update(&sid,event_id,update)=>{}
                            }
                        }
                    }
                }
            }
            {
                let mut attached = bridge.attached.write();
                if token.is_cancelled() {
                    return;
                }
                attached.remove(&sid);
            }
            if let Some(r) = bridge.sessions.write().get_mut(&sid) {
                r.tasks.clear();
                r.hydrated = false;
                r.pending_raw.clear();
                r.last_event_id = 0;
            }
            let _ = bridge.state_tx.send(());
            let _ = bridge.session_tx.send(sid.clone());
            tokio::time::sleep(std::time::Duration::from_secs(2)).await;
            if bridge.ready()
                && (bridge.readers.read().contains_key(&sid)
                    || bridge
                        .sessions
                        .read()
                        .get(&sid)
                        .is_some_and(|r| r.state != LinkSessionState::Idle))
            {
                bridge.ensure_attached(&sid);
            }
        });
    }

    fn sync_tasks(&self, sid: &str, work: Vec<pb::AgentHostBackgroundWork>) {
        let mut sessions = self.sessions.write();
        if let Some(rec) = sessions.get_mut(sid) {
            let tasks = super::tasks::summarize(work, &rec.tasks, crate::storage::now_ms());
            if rec.tasks != tasks {
                let settled = tasks.is_empty();
                rec.tasks = tasks;
                let _ = self.state_tx.send(());
                drop(sessions);
                if settled {
                    self.release_idle(sid);
                }
            }
        }
    }

    pub fn agent(&self) -> &CursorRemoteAdapter {
        &self.adapter
    }

    fn sync_interactions(&self, sid: &str, pending: Vec<CursorPendingInteraction>) {
        let mut sessions = self.sessions.write();
        let Some(rec) = sessions.get_mut(sid) else {
            return;
        };
        let incoming: BTreeMap<_, _> = pending
            .into_iter()
            .map(|i| (i.interaction_id.clone(), i))
            .collect();
        if incoming == rec.pending_raw {
            return;
        }
        let new: Vec<_> = incoming
            .keys()
            .filter(|id| !rec.pending_raw.contains_key(*id))
            .cloned()
            .collect();
        rec.pending_raw = incoming;
        if !rec.pending_raw.is_empty() {
            rec.state = LinkSessionState::AwaitingInput;
        } else if rec.state == LinkSessionState::AwaitingInput {
            rec.state = LinkSessionState::Running;
        }
        let title = rec.title.clone();
        drop(sessions);
        for id in new {
            self.notify(sid, &title, NotifyKind::NeedsInput, &id, Some(id.clone()));
        }
        let _ = self.session_tx.send(sid.to_owned());
        let _ = self.state_tx.send(());
    }

    async fn handle_session_update(
        &self,
        session_id: &str,
        event_id: u64,
        update: CursorSessionEventUpdate,
    ) {
        if let CursorSessionEventUpdate::ConversationState(mut state) = update {
            let older: Arc<[Vec<u8>]> = state
                .turns
                .drain(..state.turns.len().saturating_sub(12))
                .collect();
            match hydrate_conversation_state(&self.adapter, session_id, &state).await {
                Ok(hydrated) => {
                    let req_ids: Vec<String> = hydrated
                        .items
                        .iter()
                        .filter_map(|i| i.request_id.clone())
                        .collect();
                    let metrics_map = fetch_turn_metrics_by_request_id(&self.store, &req_ids).await;

                    // Attach turn metrics to the last assistant message of each request_id.
                    let mut last_asst_idx: BTreeMap<String, usize> = BTreeMap::new();
                    for (idx, h) in hydrated.items.iter().enumerate() {
                        if matches!(h.item, LinkSessionItem::Assistant { .. }) {
                            if let Some(rid) = h.request_id.as_ref() {
                                last_asst_idx.insert(rid.clone(), idx);
                            }
                        }
                    }
                    let mut items: Vec<LinkSessionItem> =
                        hydrated.items.into_iter().map(|h| h.item).collect();
                    for (rid, idx) in last_asst_idx {
                        if let Some(m) = metrics_map.get(&rid) {
                            if let Some(LinkSessionItem::Assistant { metrics, .. }) =
                                items.get_mut(idx)
                            {
                                *metrics = Some(m.clone());
                            }
                        }
                    }

                    let preview = derive_preview(&items);
                    let _lock = self.review_lock.lock().await;
                    let (ws_path, accepted_snapshot) = {
                        let sessions = self.sessions.read();
                        sessions
                            .get(session_id)
                            .map(|r| (r.workspace_paths.clone(), r.accepted_digests.clone()))
                            .unwrap_or_default()
                    };
                    let mut hydrated_file_states = hydrated.file_states;
                    // A late edit's "before" is not the session baseline.
                    if !older.is_empty() {
                        for (path, file) in &mut hydrated_file_states {
                            if !state.file_states_v2.contains_key(path) {
                                file.known = false;
                            }
                        }
                    }
                    let computed_changes = if !ws_path.is_empty() {
                        let ws = ws_path;
                        if hydrated_file_states.is_empty() {
                            Vec::new()
                        } else {
                            changes::rebase(
                                &self.store,
                                &ws,
                                &mut hydrated_file_states,
                                &accepted_snapshot,
                            )
                            .await;
                            let fs_clone = hydrated_file_states.clone();
                            tokio::task::spawn_blocking(move || {
                                changes::compute_session_file_changes(
                                    &ws,
                                    &fs_clone,
                                    &accepted_snapshot,
                                )
                            })
                            .await
                            .unwrap_or_default()
                        }
                    } else {
                        Vec::new()
                    };

                    let mut sessions = self.sessions.write();
                    if let Some(entry) = sessions.get_mut(session_id) {
                        if !items.is_empty() || !entry.hydrated {
                            entry.items = items;
                        }
                        if entry.title.starts_with("Cursor · ") {
                            if let Some(first_title) = entry.items.iter().find_map(|it| match it {
                                LinkSessionItem::User { text, images, .. } => {
                                    let t = text.trim();
                                    if !t.is_empty() {
                                        Some(t.chars().take(40).collect::<String>())
                                    } else if !images.is_empty() {
                                        Some(format!("[{} image(s)]", images.len()))
                                    } else {
                                        None
                                    }
                                }
                                _ => None,
                            }) {
                                entry.title = first_title;
                            }
                        }
                        entry.older = older;
                        entry.context_usage = hydrated.context_usage;
                        entry.mode = hydrated.mode;
                        entry.file_states = hydrated_file_states;
                        entry.file_changes = computed_changes;
                        if preview.is_some() {
                            entry.preview = preview;
                        }
                        if event_id > entry.last_event_id {
                            entry.last_event_id = event_id;
                        }
                        entry.hydrated = true;
                    }
                    drop(sessions);

                    let _ = self.session_tx.send(session_id.to_owned());
                    let _ = self.state_tx.send(());
                }
                Err(error) => {
                    tracing::warn!(%error, session_id, "failed to hydrate Cursor session history blobs");
                }
            }
            return;
        }
        self.apply_session_update(session_id, event_id, update);
    }

    fn apply_session_update(
        &self,
        session_id: &str,
        event_id: u64,
        update: CursorSessionEventUpdate,
    ) {
        let now = crate::storage::now_ms();
        let pending_changed = matches!(
            &update,
            CursorSessionEventUpdate::TurnAwaitingInput(_)
                | CursorSessionEventUpdate::InteractionResolved { .. }
                | CursorSessionEventUpdate::TurnStarted { .. }
        );
        let mut settled = false;
        let mut alert = None;
        let mut should_refresh_files = false;
        let mut recompute_files_now = false;
        let mut hydrate_user_image_blobs = None;
        let mut sessions = self.sessions.write();
        let entry = sessions
            .entry(session_id.to_owned())
            .or_insert_with(|| SessionRecord {
                session_id: session_id.to_owned(),
                workspace_paths: vec![],
                pinned: false,
                archived: false,
                tasks: vec![],
                title: format!("Cursor · {}", short_id(session_id)),
                state: LinkSessionState::Running,
                active_turn_id: None,
                updated_at_ms: now,
                items: Vec::new(),
                pending_raw: BTreeMap::new(),
                older: Default::default(),
                last_event_id: event_id,
                hydrated: true,
                model_id: None,
                model_params: None,
                last_outcome: None,
                last_settlement: None,
                preview: None,
                context_usage: None,
                mode: None,
                file_states: BTreeMap::new(),
                accepted_digests: self
                    .persisted_accepted
                    .read()
                    .get(session_id)
                    .cloned()
                    .unwrap_or_default(),
                file_changes: Vec::new(),
                queued_turns: Vec::new(),
                dirty_edits_in_turn: false,
                pending_create: false,
                pending_sent_images: VecDeque::new(),
            });
        let mut title_changed = false;
        entry.last_event_id = event_id;
        entry.updated_at_ms = now;

        match update {
            CursorSessionEventUpdate::ConversationState(_) => {}
            CursorSessionEventUpdate::UserMessage {
                text,
                mut images,
                image_blob_ids,
            } => {
                if images.is_empty() {
                    if let Some(pending) = entry.pending_sent_images.pop_front() {
                        images = pending;
                    }
                } else {
                    let _ = entry.pending_sent_images.pop_front();
                }
                if entry.title.starts_with("Cursor · ") {
                    if !text.trim().is_empty() {
                        entry.title = text.trim().chars().take(40).collect();
                        title_changed = true;
                    } else if !images.is_empty() {
                        entry.title = format!("[{} image(s)]", images.len());
                        title_changed = true;
                    }
                }
                if !text.trim().is_empty() {
                    entry.preview = Some(compact_snippet(&text));
                } else if !images.is_empty() {
                    entry.preview = Some(format!("[{} image(s)]", images.len()));
                }
                let id = format!("u-{}", entry.items.len());
                if images.is_empty() && !image_blob_ids.is_empty() {
                    hydrate_user_image_blobs = Some((id.clone(), image_blob_ids));
                }
                entry.items.push(LinkSessionItem::User { id, text, images });
            }
            CursorSessionEventUpdate::ThinkingDelta { text } => {
                if let Some(LinkSessionItem::Thinking {
                    text: buf,
                    duration_ms: None,
                    ..
                }) = entry.items.last_mut()
                {
                    buf.push_str(&text);
                } else {
                    let id = format!("th-{}", entry.items.len());
                    entry.items.push(LinkSessionItem::Thinking {
                        id,
                        text,
                        duration_ms: None,
                    });
                }
            }
            CursorSessionEventUpdate::ThinkingCompleted { duration_ms } => {
                if let Some(LinkSessionItem::Thinking {
                    duration_ms: slot, ..
                }) = entry
                    .items
                    .iter_mut()
                    .rev()
                    .find(|i| matches!(i, LinkSessionItem::Thinking { .. }))
                {
                    if slot.is_none() {
                        *slot = Some(duration_ms.unwrap_or(1_000));
                    }
                }
            }
            CursorSessionEventUpdate::TextDelta { text } => {
                if let Some(LinkSessionItem::Assistant { text: buf, .. }) = entry.items.last_mut() {
                    buf.push_str(&text);
                    if !buf.trim().is_empty() {
                        entry.preview = Some(compact_snippet(buf));
                    }
                } else {
                    if !text.trim().is_empty() {
                        entry.preview = Some(compact_snippet(&text));
                    }
                    let id = format!("a-{}", entry.items.len());
                    entry.items.push(LinkSessionItem::Assistant {
                        id,
                        text,
                        metrics: None,
                    });
                }
            }
            CursorSessionEventUpdate::ToolStarted { call_id, summary } => {
                if summary.name == "edit_file" {
                    entry.dirty_edits_in_turn = true;
                }
                let id = format!("tool-{call_id}");
                entry.items.push(LinkSessionItem::Tool {
                    id,
                    call_id,
                    name: summary.name,
                    status: summary.status,
                    output: summary.output,
                    title: summary.title,
                    file_path: summary.file_path,
                    added_lines: summary.added_lines,
                    removed_lines: summary.removed_lines,
                    diff: summary.diff,
                    duration_ms: summary.duration_ms,
                });
            }
            CursorSessionEventUpdate::ToolCompleted { call_id, summary } => {
                if let Some(summary) = summary {
                    if let (Some(path), Some(initial_bytes)) = (
                        summary.file_path.as_ref().filter(|p| !p.is_empty()),
                        summary.edit_initial_bytes,
                    ) {
                        entry
                            .file_states
                            .entry(path.clone())
                            .or_insert(HydratedFileState {
                                known: initial_bytes.is_some(),
                                initial_bytes,
                                content_blob_id: None,
                            });
                        recompute_files_now = true;
                    }
                    if let Some(LinkSessionItem::Tool {
                        name,
                        status,
                        output,
                        title,
                        file_path,
                        added_lines,
                        removed_lines,
                        diff,
                        duration_ms,
                        ..
                    }) = entry.items.iter_mut().rev().find(
                        |i| matches!(i, LinkSessionItem::Tool { call_id: cid, .. } if cid == &call_id),
                    ) {
                        if !summary.name.is_empty() && summary.name != "tool" {
                            *name = summary.name;
                        }
                        *status = summary.status;
                        if !summary.output.is_empty() {
                            *output = summary.output;
                        }
                        if summary.title.is_some() {
                            *title = summary.title;
                        }
                        if summary.file_path.is_some() {
                            *file_path = summary.file_path;
                        }
                        if summary.added_lines.is_some() {
                            *added_lines = summary.added_lines;
                        }
                        if summary.removed_lines.is_some() {
                            *removed_lines = summary.removed_lines;
                        }
                        if summary.diff.is_some() {
                            *diff = summary.diff;
                        }
                        if summary.duration_ms.is_some() {
                            *duration_ms = summary.duration_ms;
                        }
                    }
                } else if let Some(LinkSessionItem::Tool { status, .. }) = entry
                    .items
                    .iter_mut()
                    .rev()
                    .find(|i| matches!(i, LinkSessionItem::Tool { call_id: cid, .. } if cid == &call_id))
                {
                    *status = "completed".into();
                }
            }
            CursorSessionEventUpdate::ToolEditDelta { call_id, delta } => {
                if let Some(LinkSessionItem::Tool { output, .. }) = entry.items.iter_mut().rev().find(
                    |i| matches!(i, LinkSessionItem::Tool { call_id: cid, .. } if cid == &call_id),
                ) {
                    if output.len() < 32 * 1024 {
                        output.push_str(&delta);
                    }
                }
            }
            CursorSessionEventUpdate::ShellOutput { text } => {
                // ShellOutputDelta has no call ID. Never mix concurrent commands.
                let mut running = entry.items.iter_mut().filter_map(|i| match i {
                    LinkSessionItem::Tool {
                        name,
                        status,
                        output,
                        ..
                    } if name == "shell" && status == "running" => Some(output),
                    _ => None,
                });
                if let (Some(output), None) = (running.next(), running.next()) {
                    output.push_str(&text);
                    if output.len() > 8192 {
                        *output = crate::cursor::remote_host::history::shell_tail(output);
                    }
                }
            }
            CursorSessionEventUpdate::TurnStarted { turn_id } => {
                entry.state = LinkSessionState::Running;
                entry.queued_turns.retain(|q| q.turn_id != turn_id);
                entry.active_turn_id = Some(turn_id);
                entry.last_outcome = None;
            }
            CursorSessionEventUpdate::TurnAwaitingInput(interaction) => {
                if !entry.pending_raw.contains_key(&interaction.interaction_id) {
                    alert = Some((
                        NotifyKind::NeedsInput,
                        interaction.interaction_id.clone(),
                        Some(interaction.interaction_id.clone()),
                    ));
                }
                entry.state = LinkSessionState::AwaitingInput;
                entry
                    .pending_raw
                    .insert(interaction.interaction_id.clone(), interaction);
            }
            CursorSessionEventUpdate::InteractionResolved { interaction_id } => {
                entry.pending_raw.remove(&interaction_id);
                if entry.pending_raw.is_empty() && entry.state == LinkSessionState::AwaitingInput {
                    entry.state = LinkSessionState::Running;
                }
            }
            CursorSessionEventUpdate::TurnSettled {
                detail,
                turn_id,
                outcome,
            } => {
                // The catalogue can already be showing a newer turn.
                if entry
                    .active_turn_id
                    .as_ref()
                    .is_some_and(|active| active != &turn_id)
                {
                    return;
                }
                entry.last_outcome = map_turn_outcome(Some(outcome));
                entry.last_settlement = Some((
                    turn_id.clone(),
                    entry.last_outcome.as_deref() == Some("completed") && !turn_id.is_empty(),
                ));
                if entry.state != LinkSessionState::Idle {
                    alert = Some((NotifyKind::TurnDone, turn_id, None));
                }
                entry.state = LinkSessionState::Idle;
                entry.active_turn_id = None;
                entry.pending_raw.clear();
                settled = true;
                should_refresh_files = entry.dirty_edits_in_turn || !entry.file_states.is_empty();
                entry.dirty_edits_in_turn = false;
                if let Some(detail) = detail.filter(|d| !d.trim().is_empty()) {
                    entry.preview = Some(compact_snippet(&detail));
                    let id = format!("n-{}", entry.items.len());
                    entry
                        .items
                        .push(LinkSessionItem::Notice { id, text: detail });
                }
            }
        }
        let title = entry.title.clone();
        drop(sessions);
        if let Some((kind, key, id)) = alert {
            self.notify(session_id, &title, kind, &key, id);
        }
        let _ = self.session_tx.send(session_id.to_owned());
        if title_changed || settled || pending_changed {
            let _ = self.state_tx.send(());
        }

        if let Some((item_id, blob_specs)) = hydrate_user_image_blobs {
            let bridge = self.clone();
            let sid = session_id.to_owned();
            tokio::spawn(async move {
                let ids: Vec<Vec<u8>> = blob_specs.iter().map(|(id, _)| id.clone()).collect();
                if let Ok(blobs) = bridge.adapter.get_session_blobs(&sid, ids).await {
                    let mut hydrated_imgs = Vec::new();
                    for (bid, mime) in blob_specs {
                        if let Some(raw) = blobs.get(&bid) {
                            if !raw.is_empty() && raw.len() <= 4 * 1024 * 1024 {
                                hydrated_imgs.push(LinkImagePreview {
                                    mime_type: mime,
                                    data_b64: STANDARD.encode(raw),
                                });
                            }
                        }
                    }
                    if !hydrated_imgs.is_empty() {
                        let mut guard = bridge.sessions.write();
                        if let Some(rec) = guard.get_mut(&sid) {
                            if let Some(LinkSessionItem::User { images, .. }) = rec
                                .items
                                .iter_mut()
                                .rev()
                                .find(|i| matches!(i, LinkSessionItem::User { id, .. } if id == &item_id))
                            {
                                if images.is_empty() {
                                    *images = hydrated_imgs;
                                    drop(guard);
                                    let _ = bridge.session_tx.send(sid);
                                }
                            }
                        }
                    }
                }
            });
        }

        if recompute_files_now && !settled {
            let bridge = self.clone();
            let sid = session_id.to_owned();
            tokio::spawn(async move {
                bridge.recompute_session_changes(&sid).await;
            });
        }

        if settled {
            let bridge = self.clone();
            let sid = session_id.to_owned();
            tokio::spawn(async move {
                if let Some(m) = fetch_latest_conversation_metrics(&bridge.store, &sid).await {
                    let mut guard = bridge.sessions.write();
                    if let Some(rec) = guard.get_mut(&sid) {
                        if let Some(LinkSessionItem::Assistant { metrics, .. }) = rec
                            .items
                            .iter_mut()
                            .rev()
                            .find(|i| matches!(i, LinkSessionItem::Assistant { .. }))
                        {
                            if metrics.is_none() {
                                *metrics = Some(m);
                                drop(guard);
                                let _ = bridge.session_tx.send(sid.clone());
                            }
                        }
                    }
                }
                if should_refresh_files {
                    bridge.refresh_session_changes(&sid).await;
                }
                bridge.release_idle(&sid);
            });
        }
    }

    async fn refresh_session_changes(&self, session_id: &str) {
        // Pull a fresh ConversationState snapshot (with updated file_states_v2 & token_details)
        // when edits occurred during a live turn.
        if let Ok(mut stream) = self.adapter.attach_session(session_id, None) {
            let state_opt = tokio::time::timeout(std::time::Duration::from_millis(1_500), async {
                while let Some(Ok((_eid, update))) = stream.next().await {
                    if let Some(CursorSessionEventUpdate::ConversationState(state)) = update {
                        return Some(state);
                    }
                }
                None
            })
            .await
            .ok()
            .flatten();

            if let Some(mut state) = state_opt {
                if !state.file_states_v2.is_empty() {
                    state.turns.clear();
                }
                if let Ok(hydrated) =
                    hydrate_conversation_state(&self.adapter, session_id, &state).await
                {
                    let mut guard = self.sessions.write();
                    if let Some(rec) = guard.get_mut(session_id) {
                        if !state.file_states_v2.is_empty() {
                            // The fast refresh skipped turn history. Keep edits present only there.
                            rec.file_states.extend(hydrated.file_states);
                        } else if !hydrated.file_states.is_empty() {
                            rec.file_states = hydrated.file_states;
                        }
                        if hydrated.mode.is_some() {
                            rec.mode = hydrated.mode;
                        }
                        if hydrated.context_usage.is_some() {
                            rec.context_usage = hydrated.context_usage;
                        }
                    }
                }
            }
        }

        self.recompute_session_changes(session_id).await;
    }

    async fn recompute_session_changes(&self, session_id: &str) {
        let _lock = self.review_lock.lock().await;
        let snapshot = {
            let guard = self.sessions.read();
            guard.get(session_id).map(|r| {
                let ws = r.workspace_paths.clone();
                (ws, r.file_states.clone(), r.accepted_digests.clone())
            })
        };
        let Some((ws, mut file_states, accepted)) = snapshot else {
            return;
        };
        changes::rebase(&self.store, &ws, &mut file_states, &accepted).await;
        let computed = tokio::task::spawn_blocking(move || {
            changes::compute_session_file_changes(&ws, &file_states, &accepted)
        })
        .await
        .unwrap_or_default();

        let changed = {
            let mut guard = self.sessions.write();
            if let Some(rec) = guard.get_mut(session_id) {
                if rec.file_changes != computed {
                    rec.file_changes = computed;
                    true
                } else {
                    false
                }
            } else {
                false
            }
        };
        if changed {
            let _ = self.session_tx.send(session_id.to_owned());
        }
    }

    pub(super) async fn list_skills(
        &self,
        client: Option<&str>,
        access: &super::access::Access,
    ) -> Result<Vec<LinkSkill>> {
        self.ensure_client_available(client)?;
        let mut paths = self.allowed_workspaces();
        paths.retain(|p| access.covers(std::slice::from_ref(p)));
        let web = matches!(access, super::access::Access::Web(_));
        if web && paths.is_empty() {
            return Ok(vec![]);
        }
        let raw = self.adapter.list_skills(paths.clone()).await?;
        let live = self.allowed_workspaces();
        Ok(raw
            .into_iter()
            .filter(|s| {
                !web || s.source == "built_in"
                    || (s.source == "workspace"
                        && paths
                            .iter()
                            .any(|p| live.contains(p) && super::access::in_root(p, &s.folder_path)))
            })
            .map(|s| LinkSkill {
                name: s.name,
                description: s.description,
                source: s.source,
                enabled: s.enabled,
                folder_path: if web { String::new() } else { s.folder_path },
            })
            .collect())
    }

    pub async fn state_snapshot(&self) -> LinkStateSnapshot {
        let cursor_exposed = self.is_client_exposed(HarnessClient::Cursor);
        let cursor_connected = cursor_exposed && self.adapter.is_connected();
        let running =
            cursor_connected || (cursor_exposed && crate::local_app::is_cursor_running().await);
        let last = self.last_disconnect_ms.load(Ordering::Acquire);
        let clients: Vec<LinkClientStatus> = HarnessClient::ALL
            .into_iter()
            .map(|id| {
                let supported = is_remote_client_supported(id);
                let enabled = self.is_client_exposed(id);
                let connected = match id {
                    HarnessClient::Cursor => cursor_connected,
                    HarnessClient::Codex
                    | HarnessClient::ClaudeCode
                    | HarnessClient::ClaudeDesktop => false,
                };
                LinkClientStatus {
                    process_running: id == HarnessClient::Cursor && running,
                    last_disconnect_ms: (id == HarnessClient::Cursor && last != 0).then_some(last),
                    ready: connected && self.ready(),
                    epoch: self.epoch(),
                    id: remote_client_wire_id(id).to_owned(),
                    label: remote_client_label(id).to_owned(),
                    supported,
                    enabled,
                    connected,
                }
            })
            .collect();

        let models = self.list_models().await;
        let workspaces = if cursor_exposed {
            self.workspaces
                .read()
                .iter()
                .map(|path| LinkWorkspace {
                    name: Path::new(path)
                        .file_name()
                        .and_then(|n| n.to_str())
                        .unwrap_or(path)
                        .to_owned(),
                    path: path.clone(),
                    clients: vec!["cursor".into()],
                })
                .collect()
        } else {
            Vec::new()
        };
        let mut sessions: Vec<LinkSessionSummary> = if cursor_exposed {
            self.sessions
                .read()
                .values()
                .map(SessionRecord::to_summary)
                .collect()
        } else {
            Vec::new()
        };
        sessions.sort_by_key(|a| std::cmp::Reverse(a.updated_at_ms));
        LinkStateSnapshot {
            clients,
            workspaces,
            sessions,
            models,
        }
    }

    async fn list_models(&self) -> Vec<LinkModelOption> {
        let Ok(listed) = crate::api::byok::listed_models(&self.store, &self.plugins).await else {
            return Vec::new();
        };
        let exposed = self.exposed_clients.read().clone();
        listed
            .into_iter()
            .filter_map(|m| {
                let clients: Vec<String> = HarnessClient::ALL
                    .into_iter()
                    .filter(|c| exposed.contains(c) && m.visible_for(*c))
                    .map(|c| remote_client_wire_id(c).to_owned())
                    .collect();
                if clients.is_empty() {
                    return None;
                }
                let context_options = model_catalog::context_options(m.context_window_tokens)
                    .into_iter()
                    .map(|(value, label)| LinkChoiceOption { value, label })
                    .collect();
                let effort_options = model_catalog::EFFORTS
                    .into_iter()
                    .filter(|(v, _)| {
                        m.reasoning_levels.is_empty() || m.reasoning_levels.iter().any(|l| l == v)
                    })
                    .map(|(value, label)| LinkChoiceOption {
                        value: value.to_owned(),
                        label: label.to_owned(),
                    })
                    .collect();
                let default_effort = Some(default_effort(&m.reasoning_levels));
                Some(LinkModelOption {
                    // Cursor's BYOK catalog identifies models by `internal_id`
                    // (`model.id` for providers and `plugin:<plugin>/<provider>/<model>` for plugins).
                    id: m.internal_id,
                    label: m.display_name,
                    group: m.group_label,
                    reasoning_levels: m.reasoning_levels,
                    clients,
                    context_options,
                    effort_options,
                    supports_fast: true,
                    default_context: Some(model_catalog::DEFAULT_CONTEXT.to_owned()),
                    default_effort,
                })
            })
            .collect()
    }

    pub async fn create_session(
        &self,
        client: Option<&str>,
        workspace_path: Option<String>,
    ) -> Result<String> {
        self.ensure_client_available(client)?;
        let mut chosen = workspace_path
            .as_deref()
            .map(str::trim)
            .filter(|p| !p.is_empty())
            .map(str::to_owned);
        if chosen.is_none() {
            if self.workspaces.read().is_empty() {
                self.refresh_workspaces().await;
            }
            chosen = self
                .sessions
                .read()
                .values()
                .find_map(|s| s.workspace_paths.first().cloned())
                .or_else(|| self.workspaces.read().iter().next().cloned());
        }
        let Some(ws) = chosen else {
            return Err(Error::Config(
                "Cursor has no known workspace yet; open a project folder and start at least one chat in Cursor first".into(),
            ));
        };
        if !self.allowed_workspaces().contains(&ws) {
            return Err(Error::Config("workspace not open".into()));
        }
        let paths = vec![ws.clone()];
        let session_id = self.adapter.create_session(paths.clone()).await?;
        self.workspaces.write().insert(ws.clone());
        let now = crate::storage::now_ms();
        self.sessions.write().insert(
            session_id.clone(),
            SessionRecord {
                session_id: session_id.clone(),
                workspace_paths: vec![ws],
                pinned: false,
                archived: false,
                tasks: vec![],
                title: format!("Cursor · {}", short_id(&session_id)),
                state: LinkSessionState::Idle,
                active_turn_id: None,
                updated_at_ms: now,
                items: Vec::new(),
                pending_raw: BTreeMap::new(),
                older: Default::default(),
                last_event_id: 0,
                hydrated: true,
                model_id: None,
                model_params: None,
                last_outcome: None,
                last_settlement: None,
                preview: None,
                context_usage: None,
                mode: Some("agent".into()),
                file_states: BTreeMap::new(),
                accepted_digests: BTreeMap::new(),
                file_changes: Vec::new(),
                queued_turns: Vec::new(),
                dirty_edits_in_turn: false,
                pending_create: true,
                pending_sent_images: VecDeque::new(),
            },
        );
        let _ = self.state_tx.send(());
        Ok(session_id)
    }

    #[allow(clippy::too_many_arguments)]
    pub async fn send_message(
        &self,
        client: Option<&str>,
        session_id: &str,
        text: &str,
        mode: Option<String>,
        model_id: Option<String>,
        model_params: Option<LinkModelParams>,
        images: &[LinkImageAttachment],
        operation_id: &str,
    ) -> Result<String> {
        self.ensure_client_available(client)?;
        // An absent model lets Cursor prepareRemoteSend resolve the live composer.
        // A bare session model ID would replace its selected variant with an empty one.
        let (resolved_model_id, model_params) = match clean_opt(model_id.as_deref()) {
            None => (None, None),
            Some(requested) => {
                let listed = crate::api::byok::listed_models(&self.store, &self.plugins).await?;
                let model = listed
                    .iter()
                    .find(|m| m.internal_id == requested || m.public_id == requested)
                    .ok_or_else(|| Error::Config("selected model is no longer available".into()))?;
                let sessions = self.sessions.read();
                let previous = sessions
                    .get(session_id)
                    .filter(|s| s.model_id.as_ref() == Some(&model.internal_id))
                    .and_then(|s| s.model_params.as_ref());
                let params = complete_model_params(
                    model_params.unwrap_or_default(),
                    previous,
                    &model.reasoning_levels,
                );
                (Some(model.internal_id.clone()), Some(params))
            }
        };
        let normalized_mode = mode
            .as_deref()
            .map(str::trim)
            .filter(|m| !m.is_empty())
            .map(str::to_ascii_lowercase);
        if let Some(m) = normalized_mode.as_deref() {
            set_session_mode_override(session_id, parse_agent_mode(Some(m)) as i32);
        }
        let (was_running, is_pending_create) = self
            .sessions
            .read()
            .get(session_id)
            .map(|r| (r.state == LinkSessionState::Running, r.pending_create))
            .ok_or_else(|| Error::Config("session no longer exists".into()))?;
        if !is_pending_create {
            self.ensure_attached(session_id);
        }
        // Pre-cache uploaded image bytes into local CAS so CR BYOK's `BlobSynchronizer`
        // resolves `SelectedImage.blob_id` in 0ms when Cursor runs the turn, and queue
        // previews for immediate live echo on `UserMessageAppended`.
        let mut sent_previews = Vec::new();
        for img in images.iter().take(4) {
            if let Ok(raw) = STANDARD.decode(img.data_b64.trim()) {
                if !raw.is_empty() && raw.len() <= 6 * 1024 * 1024 {
                    let _ = self.store.put_blob(&raw).await;
                    let mime_type = if img.mime_type.trim().is_empty() {
                        "image/jpeg".to_owned()
                    } else {
                        img.mime_type.trim().to_owned()
                    };
                    sent_previews.push(LinkImagePreview {
                        mime_type,
                        data_b64: img.data_b64.trim().to_owned(),
                    });
                }
            }
        }
        let pushed_preview = !sent_previews.is_empty();
        if pushed_preview {
            if let Some(record) = self.sessions.write().get_mut(session_id) {
                record.pending_sent_images.push_back(sent_previews);
            }
        }
        let send_res = self
            .adapter
            .send_message(
                session_id,
                text,
                normalized_mode.as_deref(),
                resolved_model_id,
                model_params.as_ref(),
                images,
                operation_id,
            )
            .await;
        let turn_id = match send_res {
            Ok(id) => id,
            Err(err) => {
                if pushed_preview {
                    if let Some(record) = self.sessions.write().get_mut(session_id) {
                        let _ = record.pending_sent_images.pop_back();
                    }
                }
                return Err(err);
            }
        };
        if let Some(record) = self.sessions.write().get_mut(session_id) {
            if is_pending_create {
                record.pending_create = false;
                record.hydrated = false;
            }
            // The attached stream may start or settle the turn before SendMessage replies.
            let already_settled = record
                .last_settlement
                .as_ref()
                .is_some_and(|(id, _)| id == &turn_id);
            if !already_settled && record.active_turn_id.as_ref() != Some(&turn_id) {
                if was_running {
                    record.queued_turns.push(LinkQueuedTurn {
                        turn_id: turn_id.clone(),
                        text: compact_snippet(text),
                    });
                } else if record.active_turn_id.is_none() {
                    record.state = LinkSessionState::Running;
                    record.last_outcome = None;
                    record.active_turn_id = Some(turn_id.clone());
                }
            }
            record.updated_at_ms = crate::storage::now_ms();
            if normalized_mode.is_some() {
                record.mode = normalized_mode;
            }
        }
        if is_pending_create {
            self.ensure_attached(session_id);
        }
        let _ = self.state_tx.send(());
        let _ = self.session_tx.send(session_id.to_owned());
        Ok(turn_id)
    }

    pub async fn review_files(
        &self,
        sid: &str,
        targets: Vec<remote_protocol::ReviewTarget>,
        undo: bool,
        automatic_turn: Option<&str>,
    ) -> Result<Vec<String>> {
        let _lock = self.review_lock.lock().await;
        self.ensure_client_available(None)?;
        let (ws, mut files, mut kept, visible) = {
            let sessions = self.sessions.read();
            let rec = sessions
                .get(sid)
                .filter(|r| {
                    r.hydrated
                        && r.state == LinkSessionState::Idle
                        && r.pending_raw.is_empty()
                        && r.queued_turns.is_empty()
                        && r.tasks.is_empty()
                        && automatic_turn.is_none_or(|id| {
                            !undo
                                && r.completed_turn() == Some(id)
                                && r.last_outcome.as_deref() == Some("completed")
                                && targets.iter().all(|t| {
                                    r.file_changes
                                        .iter()
                                        .any(|f| f.path == t.path && f.matches_cursor)
                                })
                        })
                })
                .ok_or_else(|| Error::Config("session is not ready for review".into()))?;
            (
                rec.workspace_paths.clone(),
                rec.file_states.clone(),
                rec.accepted_digests.clone(),
                rec.file_changes.clone(),
            )
        };
        if ws.is_empty() || !ws.iter().all(|w| self.allowed_workspaces().contains(w)) {
            return Err(Error::Config("workspace not open".into()));
        }
        changes::rebase(&self.store, &ws, &mut files, &kept).await;
        let (kept, rows, conflicts, blobs) = tokio::task::spawn_blocking(move || {
            let root = &ws;
            let (conflicts, blobs) =
                changes::review(root, &mut files, &mut kept, &visible, &targets, undo);
            let rows = changes::compute_session_file_changes(root, &files, &kept);
            (kept, rows, conflicts, blobs)
        })
        .await
        .map_err(|e| Error::Store(e.to_string()))?;
        if !undo {
            for bytes in blobs {
                self.store.put_blob(&bytes).await?;
            }
            self.save_accepted_for_session(sid, &kept).await?;
        }
        if let Some(rec) = self.sessions.write().get_mut(sid) {
            rec.accepted_digests = kept;
            rec.file_changes = rows;
        }
        let _ = self.session_tx.send(sid.to_owned());
        Ok(conflicts)
    }

    pub async fn stop_turn(&self, session_id: &str, expected: &str) -> Result<()> {
        let turn_id = self
            .sessions
            .read()
            .get(session_id)
            .and_then(|r| r.active_turn_id.clone())
            .filter(|t| t == expected && !t.is_empty())
            .ok_or_else(|| Error::Config("turn changed".into()))?;
        self.adapter
            .interrupt_turn(session_id, &turn_id, Some("Stopped from mobile".into()))
            .await
    }

    pub async fn cancel_queued(&self, session_id: &str, turn_id: &str) -> Result<()> {
        if !self
            .sessions
            .read()
            .get(session_id)
            .is_some_and(|s| s.queued_turns.iter().any(|q| q.turn_id == turn_id))
        {
            return Err(Error::Config("queued turn expired".into()));
        }
        self.adapter
            .cancel_queued_turn(session_id, turn_id, Some("Cancelled from mobile".into()))
            .await?;
        if let Some(rec) = self.sessions.write().get_mut(session_id) {
            rec.queued_turns.retain(|q| q.turn_id != turn_id);
        }
        let _ = self.session_tx.send(session_id.to_owned());
        Ok(())
    }

    pub async fn answer_interaction(
        &self,
        session_id: &str,
        interaction_id: &str,
        turn_id: &str,
        verdict: LinkVerdict,
    ) -> Result<()> {
        let pending = self
            .sessions
            .read()
            .get(session_id)
            .filter(|r| r.state == LinkSessionState::AwaitingInput)
            .and_then(|r| {
                r.pending_raw
                    .get(interaction_id)
                    .filter(|i| {
                        !turn_id.is_empty()
                            && i.turn_id == turn_id
                            && r.active_turn_id.as_ref().is_none_or(|t| *t == i.turn_id)
                    })
                    .cloned()
            })
            .ok_or_else(|| Error::Config("interaction is no longer pending".into()))?;
        let cursor_verdict = match verdict {
            LinkVerdict::Approve => CursorVerdict::Approve,
            LinkVerdict::Reject { reason } => CursorVerdict::Reject { reason },
            LinkVerdict::Answers { answers } => CursorVerdict::Answers {
                answers: answers
                    .into_iter()
                    .map(|a: LinkQuestionAnswer| CursorQuestionAnswer {
                        question_id: a.question_id,
                        selected_option_ids: a.selected_option_ids,
                        freeform_text: a.freeform_text,
                    })
                    .collect(),
            },
        };
        let accepted = self
            .adapter
            .respond_to_interaction(session_id, &pending, &cursor_verdict)
            .await?;
        if let Some(record) = self.sessions.write().get_mut(session_id) {
            if record.pending_raw.get(interaction_id) != Some(&pending) {
                return if accepted {
                    Ok(())
                } else {
                    Err(Error::Config("interaction is no longer pending".into()))
                };
            }
            record.pending_raw.remove(interaction_id);
            if record.pending_raw.is_empty() && record.state == LinkSessionState::AwaitingInput {
                record.state = LinkSessionState::Running;
            }
            let _ = self.state_tx.send(());
        }
        let _ = self.session_tx.send(session_id.to_owned());
        if !accepted {
            return Err(Error::Config("interaction is no longer pending".into()));
        }
        Ok(())
    }
}

fn map_session_state(status: i32) -> LinkSessionState {
    match pb::AgentHostSessionStatus::try_from(status).ok() {
        Some(pb::AgentHostSessionStatus::Running) => LinkSessionState::Running,
        Some(pb::AgentHostSessionStatus::AwaitingInput) => LinkSessionState::AwaitingInput,
        _ => LinkSessionState::Idle,
    }
}

fn map_interaction(src: &CursorPendingInteraction) -> LinkPendingInteraction {
    LinkPendingInteraction {
        interaction_id: src.interaction_id.clone(),
        turn_id: src.turn_id.clone(),
        kind: src.kind.clone(),
        title: src.title.clone(),
        detail: src.detail.clone(),
        questions: src
            .questions
            .iter()
            .map(|q| LinkInteractionQuestion {
                id: q.id.clone(),
                prompt: q.prompt.clone(),
                allow_multiple: q.allow_multiple,
                options: q
                    .options
                    .iter()
                    .map(|o| LinkInteractionOption {
                        id: o.id.clone(),
                        label: o.label.clone(),
                    })
                    .collect(),
            })
            .collect(),
    }
}

fn extract_workspace_paths(session: &pb::AgentHostSession) -> Vec<String> {
    session
        .workspace
        .as_ref()
        .map(|w| {
            let mut paths = Vec::new();
            for root in &w.workspace_paths {
                let root = root.trim().to_owned();
                if !root.is_empty() && !paths.contains(&root) {
                    paths.push(root);
                }
            }
            paths
        })
        .unwrap_or_default()
}

fn default_effort(levels: &[String]) -> String {
    // Cursor resets the entire variant when any of the three fields is absent.
    // Prefer the catalog default, then the first supported picker choice.
    let supports = |value: &str| levels.iter().any(|level| level == value);
    if !supports(model_catalog::DEFAULT_EFFORT) {
        if let Some((value, _)) = model_catalog::EFFORTS
            .into_iter()
            .find(|(v, _)| supports(v))
        {
            return value.to_owned();
        }
    }
    model_catalog::DEFAULT_EFFORT.to_owned()
}

// Cursor resolves a catalog variant from the complete parameter tuple.
fn complete_model_params(
    mut params: LinkModelParams,
    previous: Option<&LinkModelParams>,
    levels: &[String],
) -> LinkModelParams {
    params.context = clean_opt(params.context.as_deref())
        .or_else(|| previous.and_then(|p| p.context.clone()))
        .or_else(|| Some(model_catalog::DEFAULT_CONTEXT.into()));
    params.effort = clean_opt(params.effort.as_deref())
        .or_else(|| previous.and_then(|p| p.effort.clone()))
        .or_else(|| Some(default_effort(levels)));
    params.fast = params
        .fast
        .or_else(|| previous.and_then(|p| p.fast))
        .or(Some(false));
    params
}

fn clean_opt(val: Option<&str>) -> Option<String> {
    val.map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_owned)
}

fn compact_snippet(text: &str) -> String {
    let single: String = text
        .lines()
        .map(str::trim)
        .filter(|l| !l.is_empty())
        .collect::<Vec<_>>()
        .join(" ");
    let mut out = String::new();
    for (idx, ch) in single.chars().enumerate() {
        if idx >= 80 {
            out.push('…');
            break;
        }
        out.push(ch);
    }
    out
}

fn derive_preview(items: &[LinkSessionItem]) -> Option<String> {
    for item in items.iter().rev() {
        match item {
            LinkSessionItem::Assistant { text, .. } | LinkSessionItem::User { text, .. } => {
                let s = compact_snippet(text);
                if !s.is_empty() {
                    return Some(s);
                }
            }
            LinkSessionItem::Notice { text, .. } => {
                let s = compact_snippet(text);
                if !s.is_empty() {
                    return Some(s);
                }
            }
            _ => {}
        }
    }
    None
}

fn short_id(id: &str) -> &str {
    &id[..id.len().min(8)]
}

type AcceptedDigests = BTreeMap<String, BTreeMap<String, [u8; 32]>>;

fn load_persisted_accepted(path: &Path) -> AcceptedDigests {
    let Ok(raw) = std::fs::read_to_string(path) else {
        return BTreeMap::new();
    };
    let Ok(parsed) = serde_json::from_str::<BTreeMap<String, BTreeMap<String, String>>>(&raw)
    else {
        return BTreeMap::new();
    };
    let mut out = BTreeMap::new();
    for (sid, files) in parsed {
        let mut decoded = BTreeMap::new();
        for (rel, hex_str) in files {
            if let Ok(bytes) = hex::decode(hex_str) {
                if bytes.len() == 32 {
                    let mut arr = [0u8; 32];
                    arr.copy_from_slice(&bytes);
                    decoded.insert(rel, arr);
                }
            }
        }
        if !decoded.is_empty() {
            out.insert(sid, decoded);
        }
    }
    out
}

fn save_persisted_accepted(path: &Path, data: &AcceptedDigests) -> Result<()> {
    let encoded: BTreeMap<&String, BTreeMap<&String, String>> = data
        .iter()
        .map(|(sid, files)| {
            let inner = files
                .iter()
                .map(|(rel, digest)| (rel, hex::encode(digest)))
                .collect();
            (sid, inner)
        })
        .collect();
    let json = serde_json::to_vec(&encoded)?;
    let tmp = path.with_extension("json.tmp");
    std::fs::write(&tmp, json)
        .and_then(|_| std::fs::rename(tmp, path))
        .map_err(|e| Error::Store(e.to_string()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{network::NetworkClients, plugin::PluginRuntime, secrets::MemoryVault};

    async fn test_bridge(rpc: RemoteHostRpc) -> (tempfile::TempDir, CursorRemoteBridge) {
        let dir = tempfile::tempdir().unwrap();
        let db = format!("sqlite://{}", dir.path().join("test.db").display());
        let store = Store::connect_with_vault(&db, Arc::new(MemoryVault::default()))
            .await
            .unwrap();
        let plugin_runtime = PluginRuntime::managed().unwrap();
        let plugins =
            PluginRegistry::managed(store.clone(), plugin_runtime, "2.0.6".into()).unwrap();
        let notifier = RemoteNotifier::new(store.clone(), NetworkClients::new(store.clone()));
        let bridge =
            CursorRemoteBridge::new(store, plugins, rpc, notifier, vec![HarnessClient::Cursor]);
        (dir, bridge)
    }

    #[tokio::test]
    async fn channels_recheck_live_workspace_ownership_and_revocation() {
        use crate::remote::{
            access::{Access, WebGrant},
            dispatch::{Controller, Dispatcher},
        };
        use remote_protocol::RpcMessage;
        use serde_json::json;
        let (_dir, bridge) = test_bridge(RemoteHostRpc::default()).await;
        bridge.apply_watch_event(pb::WatchAgentHostSessionsEvent {
            event: Some(pb::watch_agent_host_sessions_event::Event::Snapshot(
                pb::AgentHostSessionsSnapshot {
                    sessions: vec![pb::AgentHostSession {
                        session_id: "chat".into(),
                        workspace: Some(pb::AgentHostWorkspace {
                            workspace_paths: vec!["/work".into()],
                            ..Default::default()
                        }),
                        ..Default::default()
                    }],
                    ..Default::default()
                },
            )),
        });
        bridge.workspaces.write().insert("/work".into());
        let dispatcher = Dispatcher::new(bridge.store.clone(), bridge.clone());
        let (web, _) = dispatcher.channel(
            Controller::Web("same".into(), 1),
            "Browser".into(),
            Access::Web(WebGrant {
                roots: ["/work".into()].into(),
                ..Default::default()
            }),
            Default::default(),
        );
        let (native, _) = dispatcher.channel(
            Controller::Native("same".into()),
            "Phone".into(),
            Access::Native,
            Default::default(),
        );
        let event = RpcMessage::Event {
            ev: "state".into(),
            d: json!({"sessions":[{"session_id":"chat"}],"workspaces":[{"path":"/work"}]}),
        };
        assert!(web.push_allowed(&event));
        bridge
            .sessions
            .write()
            .get_mut("chat")
            .unwrap()
            .workspace_paths
            .push("/other".into());
        assert!(!web.push_allowed(&event));
        assert!(native.push_allowed(&event));
        for method in ["open", "send", "unpair", "notARealMethod"] {
            let result = web
                .dispatch(
                    1,
                    method,
                    json!({"session":"chat","workspace":"/work","serial":1,"device":"native"}),
                )
                .await;
            let RpcMessage::Response { e: Some(error), .. } = result else {
                panic!("must deny {method}")
            };
            assert!(error.message.contains("not authorized"));
        }
        web.close();
        assert!(matches!(
            web.dispatch(2, "state", json!({})).await,
            RpcMessage::Response { e: Some(_), .. }
        ));
        assert!(native.push_allowed(&event));
    }

    #[test]
    fn remote_model_partial_edits_keep_the_session_variant() {
        let previous = LinkModelParams {
            context: Some("1m".into()),
            effort: Some("max".into()),
            fast: Some(true),
        };
        let edit = |json| serde_json::from_value::<LinkModelParams>(json).unwrap();
        let changed = complete_model_params(
            edit(serde_json::json!({"effort":"low"})),
            Some(&previous),
            &[],
        );
        assert_eq!(changed.context.as_deref(), Some("1m"));
        assert_eq!(changed.effort.as_deref(), Some("low"));
        assert_eq!(changed.fast, Some(true));
        let changed = complete_model_params(
            edit(serde_json::json!({"context":"500k","fast":false})),
            Some(&previous),
            &[],
        );
        assert_eq!(changed.context.as_deref(), Some("500k"));
        assert_eq!(changed.effort.as_deref(), Some("max"));
        assert_eq!(changed.fast, Some(false));
        let fresh = complete_model_params(LinkModelParams::default(), None, &[]);
        assert_eq!(fresh.context.as_deref(), Some("200k"));
        assert_eq!(fresh.effort.as_deref(), Some("high"));
        assert_eq!(fresh.fast, Some(false));
        assert_eq!(default_effort(&["low".into()]), "low");
    }

    #[tokio::test]
    async fn remote_model_inherit_does_not_clear_cursor_parameters() {
        use crate::cursor::protocol::{
            connect,
            proto::aiserver::v1::remote_presence::{TunnelFrame, FRAME_KIND_RESPONSE},
        };
        use prost::Message;
        use tokio_stream::wrappers::UnboundedReceiverStream;

        let rpc = RemoteHostRpc::default();
        let (tx, rx) = tokio::sync::mpsc::unbounded_channel();
        let mut outgoing = Box::pin(rpc.accept(UnboundedReceiverStream::new(rx)));
        outgoing.next().await.unwrap().unwrap();
        let (_dir, bridge) = test_bridge(rpc.clone()).await;
        let params = LinkModelParams {
            context: Some("1m".into()),
            effort: Some("max".into()),
            fast: Some(false),
        };
        let requested = crate::cursor::remote_host::build_requested_model("flash", Some(&params));
        bridge.apply_watch_event(pb::WatchAgentHostSessionsEvent {
            event: Some(pb::watch_agent_host_sessions_event::Event::Snapshot(
                pb::AgentHostSessionsSnapshot {
                    sessions: vec![pb::AgentHostSession {
                        session_id: "s".into(),
                        model_id: Some("flash".into()),
                        requested_model: Some(pb::AgentHostRequestedModel {
                            model_id: "flash".into(),
                            parameters: requested.parameters,
                            ..Default::default()
                        }),
                        ..Default::default()
                    }],
                },
            )),
        });
        bridge
            .attached
            .write()
            .insert("s".into(), CancellationToken::new());
        let send = bridge.send_message(
            None,
            "s",
            "continue",
            Some("agent".into()),
            None,
            None,
            &[],
            "op",
        );
        let reply = async {
            let raw = outgoing.next().await.unwrap().unwrap();
            let frame: TunnelFrame = connect::decode_unary(&raw).unwrap();
            assert!(frame.method.ends_with("/SendAction"));
            let action = pb::SendAgentHostActionRequest::decode(frame.data.as_slice()).unwrap();
            assert!(action.model_id.is_none());
            assert!(action.requested_model.is_none());
            let res = TunnelFrame {
                kind: FRAME_KIND_RESPONSE,
                data: pb::SendAgentHostActionResponse {
                    turn_id: "t".into(),
                }
                .encode_to_vec(),
                ..frame
            };
            tx.send(Ok(connect::encode_message(&res).unwrap())).unwrap();
        };
        let (result, ()) = tokio::time::timeout(std::time::Duration::from_secs(5), async {
            tokio::join!(send, reply)
        })
        .await
        .unwrap();
        assert_eq!(result.unwrap(), "t");
        let row = bridge.session_snapshot("s").unwrap().to_summary();
        assert_eq!(row.model_params, Some(params));
        bridge.apply_watch_event(pb::WatchAgentHostSessionsEvent {
            event: Some(pb::watch_agent_host_sessions_event::Event::Updated(
                pb::AgentHostSessionUpdated {
                    session: Some(pb::AgentHostSession {
                        session_id: "s".into(),
                        model_id: Some("another".into()),
                        ..Default::default()
                    }),
                },
            )),
        });
        let switched = bridge.session_snapshot("s").unwrap().to_summary();
        assert_eq!(switched.model_id.as_deref(), Some("another"));
        assert_eq!(switched.model_params, None);
    }

    #[tokio::test]
    async fn client_exposure_filters_workspaces_sessions_and_blocks_disabled_rpc() {
        let (_dir, bridge) = test_bridge(RemoteHostRpc::default()).await;

        bridge.workspaces.write().insert("/tmp/demo-ws".into());
        assert_eq!(bridge.allowed_workspaces(), vec!["/tmp/demo-ws"]);
        assert!(bridge.ensure_client_available(Some("cursor")).is_ok());
        assert!(bridge.ensure_client_available(Some("codex")).is_err());

        let snap_open = bridge.state_snapshot().await;
        assert_eq!(snap_open.clients.len(), 4);
        assert!(snap_open.clients[0].enabled);
        assert_eq!(snap_open.workspaces.len(), 1);
        assert_eq!(snap_open.workspaces[0].clients, vec!["cursor"]);

        // An initial snapshot only makes the list ready. An open view still needs a hydrated session.
        bridge.apply_watch_event(pb::WatchAgentHostSessionsEvent {
            event: Some(pb::watch_agent_host_sessions_event::Event::Snapshot(
                pb::AgentHostSessionsSnapshot {
                    sessions: vec![pb::AgentHostSession {
                        session_id: "a".into(),
                        marks: Some(pb::AgentHostSessionMarks {
                            is_archived: true,
                            pinned_at_ms: Some(17),
                            ..Default::default()
                        }),
                        workspace: Some(pb::AgentHostWorkspace {
                            workspace_paths: vec!["/left".into(), "/right".into()],
                            ..Default::default()
                        }),
                        ..Default::default()
                    }],
                },
            )),
        });
        let row = bridge.session_snapshot("a").unwrap().to_summary();
        assert!(row.pinned && row.archived);
        assert_eq!(row.workspace_paths, ["/left", "/right"]);
        assert!(!bridge.hydrated("a"));
        assert!(!bridge.ready());
        let pending = CursorPendingInteraction {
            interaction_id: "approval".into(),
            turn_id: "t".into(),
            query_id: 42,
            kind: "tool".into(),
            title: "Test".into(),
            detail: String::new(),
            questions: vec![],
        };
        bridge.sync_interactions("a", vec![pending]);
        assert_eq!(
            bridge.session_snapshot("a").unwrap().state,
            LinkSessionState::AwaitingInput
        );
        assert!(bridge
            .answer_interaction("a", "approval", "stale", LinkVerdict::Approve)
            .await
            .unwrap_err()
            .to_string()
            .contains("no longer pending"));
        bridge.sync_interactions("a", vec![]);
        assert!(bridge
            .answer_interaction("a", "approval", "t", LinkVerdict::Approve)
            .await
            .is_err());
        {
            let mut sessions = bridge.sessions.write();
            let rec = sessions.get_mut("a").unwrap();
            rec.state = LinkSessionState::Idle;
            rec.hydrated = true;
        }
        bridge.readers.write().insert("a".into(), 2);
        for (outcome, expected) in [
            (1, Some("completed")),
            (2, Some("interrupted")),
            (3, Some("failed")),
            (0, None),
        ] {
            bridge.apply_session_update(
                "a",
                0,
                CursorSessionEventUpdate::TurnStarted {
                    turn_id: "now".into(),
                },
            );
            bridge.apply_session_update(
                "a",
                0,
                CursorSessionEventUpdate::TurnSettled {
                    turn_id: "old".into(),
                    outcome: 1,
                    detail: None,
                },
            );
            assert_eq!(
                bridge
                    .session_snapshot("a")
                    .unwrap()
                    .active_turn_id
                    .as_deref(),
                Some("now")
            );
            bridge.apply_session_update(
                "a",
                0,
                CursorSessionEventUpdate::TurnSettled {
                    turn_id: "now".into(),
                    outcome,
                    detail: None,
                },
            );
            let row = bridge.session_snapshot("a").unwrap().to_summary();
            assert_eq!(row.last_outcome.as_deref(), expected);
            assert_eq!(
                row.completed_turn_id.as_deref(),
                (outcome == 1).then_some("now")
            );
        }
        bridge.unsubscribe("a");
        assert!(bridge.hydrated("a"));
        bridge.unsubscribe("a");
        let row = bridge.session_snapshot("a").unwrap().to_summary();
        assert!(row.pinned && row.archived);
        assert_eq!(row.workspace_paths, ["/left", "/right"]);
        assert!(!bridge.hydrated("a"));

        // Disable Cursor exposure -> workspaces/sessions hidden and RPC rejected.
        bridge.set_exposed_clients(Vec::new());
        assert!(bridge.allowed_workspaces().is_empty());
        assert!(bridge.ensure_client_available(Some("cursor")).is_err());
        let snap_closed = bridge.state_snapshot().await;
        assert!(!snap_closed.clients[0].enabled);
        assert!(snap_closed.workspaces.is_empty());
        assert!(snap_closed.sessions.is_empty());
    }
}
