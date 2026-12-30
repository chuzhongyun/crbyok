//! Bridges Cursor's built-in `RemoteAgentHostPresenceService` and `AgentHostService`
//! over the local MITM proxy so remote clients can observe and drive local Cursor sessions.
mod adapter;
pub mod history;
mod interaction;
pub(crate) mod presence;
mod rpc;

use std::{
    collections::{HashMap, VecDeque},
    sync::OnceLock,
};

use parking_lot::RwLock;

use crate::cursor::protocol::proto::agent::v1 as pb;

pub(crate) use adapter::session_model;
pub use adapter::{
    agent_mode_str, build_requested_model, map_turn_outcome, parse_agent_mode, timestamp_to_ms,
    CursorInteractionOption, CursorInteractionQuestion, CursorPendingInteraction,
    CursorQuestionAnswer, CursorRemoteAdapter, CursorSessionDetail, CursorSessionEventUpdate,
    CursorSessionItem, CursorSessionSummary, CursorSkillSummary, CursorVerdict,
};
pub use history::{
    decode_conversation_blobs, hydrate_conversation_state, HydratedFileState, HydratedItem,
    HydratedSession, ToolSummary,
};
pub use rpc::RemoteHostRpc;

const MAX_REMOTE_IMAGE_ENTRIES: usize = 64;

#[derive(Default)]
struct RemoteImageStore {
    order: VecDeque<String>,
    by_message_id: HashMap<String, Vec<pb::SelectedImage>>,
}

fn remote_image_store() -> &'static RwLock<RemoteImageStore> {
    static STORE: OnceLock<RwLock<RemoteImageStore>> = OnceLock::new();
    STORE.get_or_init(|| RwLock::new(RemoteImageStore::default()))
}

/// Holds images attached to a mobile remote turn keyed by `UserMessage.message_id`.
///
/// Cursor's built-in RemoteAgentHost tunnel sanitizer rejects `SelectedImage` in `SendAction`
/// (`InvalidArgument`, code 3) while preserving `user_message.message_id` verbatim. CR BYOK
/// re-attaches these images in `compile::run::action` before message identity, multimodal
/// compilation, and checkpoint persistence so both the LLM and persisted history receive them.
pub fn register_remote_user_images(message_id: &str, images: Vec<pb::SelectedImage>) {
    let key = message_id.trim();
    if key.is_empty() || images.is_empty() {
        return;
    }
    let mut store = remote_image_store().write();
    if !store.by_message_id.contains_key(key) {
        while store.order.len() >= MAX_REMOTE_IMAGE_ENTRIES {
            if let Some(oldest) = store.order.pop_front() {
                store.by_message_id.remove(&oldest);
            }
        }
        store.order.push_back(key.to_owned());
    }
    store.by_message_id.insert(key.to_owned(), images);
}

pub fn remote_user_images(message_id: &str) -> Option<Vec<pb::SelectedImage>> {
    let key = message_id.trim();
    if key.is_empty() {
        return None;
    }
    remote_image_store().read().by_message_id.get(key).cloned()
}

pub fn remove_remote_user_images(message_id: &str) {
    let key = message_id.trim();
    if key.is_empty() {
        return;
    }
    let mut store = remote_image_store().write();
    store.by_message_id.remove(key);
    store.order.retain(|id| id != key);
}

fn mode_override_store() -> &'static RwLock<HashMap<String, i32>> {
    static STORE: OnceLock<RwLock<HashMap<String, i32>>> = OnceLock::new();
    STORE.get_or_init(|| RwLock::new(HashMap::new()))
}

/// Records the explicit `AgentMode` chosen on mobile for `session_id` so `compile::run`
/// honors `Plan` / `Ask` / `Debug` even when Cursor's `AgentHostService` forwards `UNSPECIFIED`.
pub fn set_session_mode_override(session_id: &str, mode: i32) {
    let key = session_id.trim();
    if key.is_empty() {
        return;
    }
    let mut map = mode_override_store().write();
    if map.len() > 256 {
        map.clear();
    }
    map.insert(key.to_owned(), mode);
}

pub fn session_mode_override(session_id: &str) -> Option<i32> {
    mode_override_store().read().get(session_id.trim()).copied()
}
