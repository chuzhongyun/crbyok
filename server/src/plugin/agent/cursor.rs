//! Each Cursor chat owns an independent agent process. No provider credentials,
//! synthetic system messages, or external tool loop enter this session.
use super::{run, Action, Backend, Conversation, Input, Kind, Trace};
use crate::storage::BlobId;
use parking_lot::Mutex;
use serde_json::Value;
use std::{
    collections::HashMap,
    sync::Arc,
    time::{Duration, Instant},
};
use tokio::{
    sync::{mpsc, Mutex as AsyncMutex, OwnedMutexGuard},
    task::AbortHandle,
    time::timeout,
};
use tokio_util::sync::CancellationToken;

pub(crate) struct CursorAgent {
    pub(in crate::plugin) sessions: Arc<CursorSessions>,
    pub(in crate::plugin) backend: Backend,
    pub(in crate::plugin) hidden_models: Vec<String>,
}
impl std::ops::Deref for CursorAgent {
    type Target = CursorSessions;
    fn deref(&self) -> &Self::Target {
        &self.sessions
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Choice {
    pub id: String,
    pub name: String,
    pub levels: Vec<(String, String)>,
    pub effort: Option<String>,
}

fn choices(kind: Kind, event: &Value) -> Vec<Choice> {
    let mut models = Vec::new();
    for item in event["models"].as_array().into_iter().flatten() {
        let Some(value) = item["value"].as_str().filter(|s| !s.trim().is_empty()) else {
            continue;
        };
        let label = item["label"]
            .as_str()
            .filter(|s| !s.trim().is_empty())
            .unwrap_or(value);
        let id = format!("{}{value}", kind.prefix());
        if !models.iter().any(|m: &Choice| m.id == id) {
            models.push(Choice {
                id,
                name: format!("{} · {label}", kind.name()),
                levels: item["levels"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .filter_map(|v| {
                        let level = v["value"].as_str()?;
                        Some((level.into(), v["label"].as_str().unwrap_or(level).into()))
                    })
                    .collect(),
                effort: item["effort"].as_str().map(str::to_owned),
            });
        }
    }
    models
}

#[derive(Default)]
pub(crate) struct CursorSessions {
    revoked: CancellationToken,
    discovery: AsyncMutex<()>,
    catalog: Mutex<Option<(Instant, Vec<Choice>)>>,
    chats: Mutex<HashMap<String, Arc<AsyncMutex<Option<SavedChat>>>>>,
}

impl CursorSessions {
    pub(super) fn revoke(&self) {
        self.revoked.cancel();
        self.chats.lock().clear();
        self.catalog.lock().take();
    }

    pub(in crate::plugin) async fn catalog(&self, backend: &Backend, refresh: bool) -> Vec<Choice> {
        let _guard = self.discovery.lock().await;
        if self.revoked.is_cancelled() {
            return Vec::new();
        }
        if !refresh {
            if let Some((time, models)) = &*self.catalog.lock() {
                let ttl = if models.is_empty() { 15 } else { 300 };
                if time.elapsed() < Duration::from_secs(ttl) {
                    return models.clone();
                }
            }
        }
        // Catalog discovery never downloads a CLI, initiates login or sends a prompt.
        let result = Mutex::new(None);
        let read = |event: Value| {
            if event["type"] == "catalog" {
                *result.lock() = Some(choices(backend.kind(), &event));
            }
            false
        };
        tokio::select! {
            _ = self.revoked.cancelled() => return Vec::new(),
            _ = timeout(Duration::from_secs(12),run(backend.clone(),Conversation::Catalog, &read)) => {}
        }
        if self.revoked.is_cancelled() {
            return Vec::new();
        }
        let models = result.into_inner();
        // A failed manual refresh must not wipe a valid Cursor catalog.
        if refresh && models.is_none() {
            return Vec::new();
        }
        let models = models.unwrap_or_default();
        *self.catalog.lock() = Some((Instant::now(), models.clone()));
        models
    }
}

impl CursorAgent {
    pub(crate) async fn models(&self) -> Vec<Choice> {
        let mut models = self.catalog(&self.backend, false).await;
        models.retain(|model| !self.hidden_models.contains(&model.id));
        models
    }

    pub(crate) fn checkout(
        &self,
        conversation: &str,
        history: BlobId,
    ) -> crate::Result<CursorTurn> {
        if self.revoked.is_cancelled() {
            return Err(failure("disabled"));
        }
        let slot = {
            let mut chats = self.chats.lock();
            chats.retain(|_, slot| {
                Arc::strong_count(slot) > 1
                    || slot.try_lock().map_or(true, |chat| {
                        chat.as_ref().is_some_and(|c| !c.chat.task.is_finished())
                    })
            });
            if !chats.contains_key(conversation) && chats.len() >= 8 {
                return Err(crate::Error::Protocol("Too many active agent chats".into()));
            }
            chats.entry(conversation.to_string()).or_default().clone()
        };
        let mut slot = slot.try_lock_owned().map_err(|_| {
            crate::Error::Protocol("Agent is already responding in this chat".into())
        })?;
        let chat = slot
            .take()
            .filter(|cached| cached.history == history)
            .map(|cached| cached.chat);
        Ok(CursorTurn {
            backend: self.backend.clone(),
            slot,
            chat,
            revoked: self.revoked.clone(),
        })
    }
}

struct SavedChat {
    history: BlobId,
    chat: Chat,
}

/// A cancelled or failed turn drops the process, even after the CLI finished
/// streaming. Only the checkpoint successfully published to Cursor can resume.
pub(crate) struct CursorTurn {
    backend: Backend,
    slot: OwnedMutexGuard<Option<SavedChat>>,
    chat: Option<Chat>,
    revoked: CancellationToken,
}

impl CursorTurn {
    pub(crate) fn is_fresh(&self) -> bool {
        self.chat.is_none()
    }

    pub(crate) async fn prompt(
        &mut self,
        trace: Trace,
        model: &str,
        effort: Option<&str>,
        prompt: String,
        mut output: impl FnMut(&str) -> crate::Result<()>,
    ) -> crate::Result<()> {
        let chat = self
            .chat
            .get_or_insert_with(|| Chat::start(self.backend.clone()));
        tokio::select! {
            biased;
            _ = self.revoked.cancelled() => Err(failure("disabled")),
            result = chat.prompt(trace, model, effort, prompt, &mut output) => result,
        }
    }

    pub(crate) fn commit(mut self, history: BlobId) {
        *self.slot = self.chat.map(|chat| SavedChat { history, chat });
    }
}

struct Chat {
    commands: mpsc::Sender<Input>,
    events: mpsc::Receiver<Value>,
    task: AbortHandle,
    ready: bool,
}

impl Drop for Chat {
    fn drop(&mut self) {
        self.task.abort();
    }
}

fn failure(code: &str) -> crate::Error {
    crate::Error::Protocol(match code {
        "auth" => "请在 CR BYOK 中打开对应 Agent 插件，检查登录账号并连接。".into(),
        "disabled" => "Agent: 请启用插件并允许在 Cursor 模型列表中显示。".into(),
        "effort" => "Agent: 当前模型不支持所选推理强度，请刷新模型列表后重新选择。".into(),
        "model" => "Agent: 模型不可用，请刷新 Cursor 模型列表后重新选择。".into(),
        _ => format!("Agent ({code}): 请检查官方 CLI 连接和账号状态。"),
    })
}

impl Chat {
    fn start(backend: Backend) -> Self {
        let (commands, rx) = mpsc::channel(1);
        let (tx, events) = mpsc::channel(256);
        let task = tokio::spawn(async move {
            let emit = |event| tx.try_send(event).is_ok();
            if let Err(code) = run(backend, Conversation::Cursor(rx), &emit).await {
                let _ = tx
                    .send(serde_json::json!({"type":"error","code":code}))
                    .await;
            }
        });
        Self {
            commands,
            events,
            task: task.abort_handle(),
            ready: false,
        }
    }

    async fn event(&mut self) -> crate::Result<Value> {
        let event = self.events.recv().await.ok_or_else(|| failure("closed"))?;
        match event["type"].as_str() {
            Some("auth") => Err(failure("auth")),
            Some("error") => Err(failure(event["code"].as_str().unwrap_or("closed"))),
            _ => Ok(event),
        }
    }

    async fn prompt(
        &mut self,
        trace: Trace,
        model: &str,
        effort: Option<&str>,
        text: String,
        output: &mut impl FnMut(&str) -> crate::Result<()>,
    ) -> crate::Result<()> {
        if !self.ready {
            let event = self.event().await?;
            if event["type"] != "ready" {
                return Err(failure("session"));
            }
            self.ready = true;
        }
        self.commands
            .send((
                Action::Prompt {
                    text,
                    model: Some(model.to_owned()),
                    effort: effort.map(str::to_owned),
                },
                Some(trace),
            ))
            .await
            .map_err(|_| failure("closed"))?;
        let mut done = false;
        loop {
            let event = self.event().await?;
            match event["type"].as_str() {
                Some("chunk") => output(event["text"].as_str().unwrap_or_default())?,
                Some("denied") => output("\n\n[Antigravity ACP · 工具授权请求已拒绝]\n\n")?,
                Some("done") if event["reason"] == "end_turn" => done = true,
                Some("ready") if done => return Ok(()),
                _ => return Err(failure("incomplete")),
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn display_filter_preserves_catalog_and_effort_choices() {
        for kind in Kind::ALL {
            let all = choices(
                kind,
                &serde_json::json!({"models":[
                    {"value":"a","label":"A"},
                    {"value":"b","label":"B","levels":[{"value":"high"}],"effort":"high"}
                ]}),
            );
            let mut agent = CursorAgent {
                sessions: Arc::default(),
                backend: Backend::Antigravity(None),
                hidden_models: vec![all[0].id.clone()],
            };
            *agent.catalog.lock() = Some((Instant::now(), all.clone()));
            assert_eq!(agent.models().await, all[1..]);
            agent.hidden_models.push(all[1].id.clone());
            assert!(agent.models().await.is_empty());
            agent.hidden_models.clear();
            assert_eq!(agent.models().await, all);
            agent.revoke();
            assert!(agent.models().await.is_empty());
        }
    }
}
