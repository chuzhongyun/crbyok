//! Maps conversation IDs to active conversation runtimes.

use std::{
    collections::HashMap,
    sync::{
        atomic::{AtomicU64, Ordering},
        Arc,
    },
};

use tokio::sync::{mpsc, Mutex, Notify};

use crate::{
    cursor::{
        prompting::PromptCompiler, protocol::proto::agent::v1 as pb, transport::TransportHandle,
    },
    model::{ConversationId, RunId},
    provider::Provider,
    run::{CommandResult, RunHandle},
    search::WebCache,
    storage::Store,
    tasks::TaskGroup,
};

use super::{
    CompiledMessages, MessageDelivery, PendingMessages, RunFinish, TransportCommand,
    TransportFinish,
};

#[derive(Clone)]
pub struct ConversationRegistry {
    inner: Arc<RegistryInner>,
}

#[derive(Clone)]
pub(crate) struct ConversationDependencies {
    pub store: Store,
    pub provider: Arc<dyn Provider>,
    pub compiler: PromptCompiler,
    pub web_cache: WebCache,
    /// 本地 rules 服务的 md 存储目录;编译请求上下文时合并其中的规则。
    pub local_rules_dir: Option<std::path::PathBuf>,
}

struct RegistryInner {
    current: Mutex<HashMap<ConversationId, ActiveRun>>,
    pending: Mutex<HashMap<ConversationId, PendingMessages>>,
    transports: parking_lot::Mutex<HashMap<String, RegisteredTransport>>,
    next_transport: AtomicU64,
    changed: Notify,
    pub dependencies: ConversationDependencies,
    pub(crate) tasks: TaskGroup,
}

pub(crate) type BackgroundCompletions =
    Arc<parking_lot::Mutex<HashMap<String, pb::BackgroundTaskCompletionAction>>>;

#[derive(Clone)]
struct ActiveRun {
    run_id: RunId,
    handle: RunHandle,
    background_completions: BackgroundCompletions,
}

struct RegisteredTransport {
    id: u64,
    handle: TransportHandle,
    subagents: HashMap<(String, String), BackgroundSubagent>,
}

#[derive(Default)]
struct BackgroundSubagent {
    title: Option<String>,
    completion: Option<pb::BackgroundTaskCompletion>,
    notified: bool,
}

impl BackgroundSubagent {
    fn notification(&mut self) -> Option<pb::BackgroundTaskCompletion> {
        if self.notified {
            return None;
        }
        let title = self.title.as_ref()?;
        let mut completion = self.completion.clone()?;
        completion.title.clone_from(title);
        self.notified = true;
        Some(completion)
    }
}

impl ConversationRegistry {
    pub fn new(
        store: Store,
        provider: Arc<dyn Provider>,
        compiler: PromptCompiler,
        web_cache: WebCache,
        local_rules_dir: Option<std::path::PathBuf>,
        tasks: TaskGroup,
    ) -> Self {
        Self {
            inner: Arc::new(RegistryInner {
                current: Mutex::new(HashMap::new()),
                pending: Mutex::new(HashMap::new()),
                transports: parking_lot::Mutex::new(HashMap::new()),
                next_transport: AtomicU64::new(1),
                changed: Notify::new(),
                dependencies: ConversationDependencies {
                    store,
                    provider,
                    compiler,
                    web_cache,
                    local_rules_dir,
                },
                tasks,
            }),
        }
    }

    pub(crate) fn dependencies(&self) -> &ConversationDependencies {
        &self.inner.dependencies
    }

    pub(crate) fn bind_transport(
        &self,
        handle: TransportHandle,
        receiver: mpsc::Receiver<TransportCommand>,
    ) {
        let id = self.inner.next_transport.fetch_add(1, Ordering::Relaxed);
        self.inner.transports.lock().insert(
            handle.request_id().to_owned(),
            RegisteredTransport {
                id,
                handle: handle.clone(),
                subagents: HashMap::new(),
            },
        );
        super::ConversationRuntime::spawn(
            self.clone(),
            handle,
            receiver,
            id,
            self.inner.tasks.clone(),
        );
    }

    pub(crate) fn unregister_transport(&self, request_id: &str, id: u64) {
        let mut transports = self.inner.transports.lock();
        if transports
            .get(request_id)
            .is_some_and(|entry| entry.id == id)
        {
            transports.remove(request_id);
        }
    }

    /// Only a committed Task success can declare that a child is background work.
    /// A child may finish before that result arrives, so retain its completion
    /// until both halves of the lifecycle have been observed.
    pub(crate) fn record_background_subagent(&self, parent: &TransportHandle, call: &pb::ToolCall) {
        let Some(pb::tool_call::Tool::TaskToolCall(task)) = call.tool.as_ref() else {
            return;
        };
        let Some(pb::task_result::Result::Success(success)) = task
            .result
            .as_ref()
            .and_then(|result| result.result.as_ref())
        else {
            return;
        };
        if !success.is_background {
            return;
        }
        let (Some(tool_call_id), Some(agent_id)) = (
            call.tool_call_id.as_ref().filter(|id| !id.is_empty()),
            success.agent_id.as_ref().filter(|id| !id.is_empty()),
        ) else {
            return;
        };
        let notification = {
            let mut transports = self.inner.transports.lock();
            let Some(transport) = transports.get_mut(parent.request_id()) else {
                return;
            };
            let child = transport
                .subagents
                .entry((tool_call_id.clone(), agent_id.clone()))
                .or_default();
            child.title = Some(
                task.args
                    .as_ref()
                    .map(|args| args.description.as_str())
                    .filter(|title| !title.is_empty())
                    .unwrap_or("Subagent task")
                    .to_owned(),
            );
            child
                .notification()
                .map(|completion| (transport.handle.clone(), completion))
        };
        self.send_background_notification(notification);
    }

    pub(crate) fn child_finished(&self, handle: &TransportHandle, finish: &RunFinish) {
        let Some(parent) = handle.parent() else {
            return;
        };
        let Some(agent_id) = handle.conversation_id() else {
            return;
        };
        let (status, detail) = match finish {
            RunFinish::TurnCompleted {
                background_pending: true,
                ..
            } => return,
            RunFinish::TurnCompleted { final_text, .. } => {
                (pb::BackgroundTaskStatus::Success, Some(final_text.clone()))
            }
            RunFinish::Transport(TransportFinish::Success) => {
                (pb::BackgroundTaskStatus::Success, None)
            }
            RunFinish::Transport(TransportFinish::Failed(error)) => {
                (pb::BackgroundTaskStatus::Error, Some(error.to_string()))
            }
            RunFinish::Transport(TransportFinish::Cancelled) => {
                (pb::BackgroundTaskStatus::Aborted, None)
            }
        };
        let notification = {
            let mut transports = self.inner.transports.lock();
            let Some(transport) = transports.get_mut(&parent.request_id) else {
                return;
            };
            let child = transport
                .subagents
                .entry((parent.tool_call_id.clone(), agent_id.to_owned()))
                .or_default();
            child
                .completion
                .get_or_insert_with(|| pb::BackgroundTaskCompletion {
                    task_id: parent.tool_call_id.clone(),
                    kind: pb::BackgroundTaskKind::Subagent as i32,
                    status: status as i32,
                    reason: pb::BackgroundTaskCompletionReason::TaskFinished as i32,
                    subagent_id: Some(agent_id.to_owned()),
                    tool_call_id: Some(parent.tool_call_id.clone()),
                    detail: detail.filter(|detail| !detail.is_empty()),
                    ..Default::default()
                });
            child
                .notification()
                .map(|completion| (transport.handle.clone(), completion))
        };
        self.send_background_notification(notification);
    }

    fn send_background_notification(
        &self,
        notification: Option<(TransportHandle, pb::BackgroundTaskCompletion)>,
    ) {
        let Some((parent, completion)) = notification else {
            return;
        };
        self.inner
            .tasks
            .spawn("transport.background_notification", async move {
                let _ = parent
                    .command(TransportCommand::BackgroundCompletion {
                        action: pb::BackgroundTaskCompletionAction {
                            completions: vec![completion],
                        },
                    })
                    .await;
            });
    }

    pub(crate) async fn activate(
        &self,
        conversation_id: ConversationId,
        run_id: RunId,
        handle: RunHandle,
    ) -> BackgroundCompletions {
        let background_completions = BackgroundCompletions::default();
        let previous = self.inner.current.lock().await.insert(
            conversation_id,
            ActiveRun {
                run_id: run_id.clone(),
                handle,
                background_completions: background_completions.clone(),
            },
        );
        if let Some(previous) = previous.filter(|previous| previous.run_id != run_id) {
            previous.handle.cancel();
        }
        background_completions
    }

    pub async fn deliver(
        &self,
        conversation_id: &ConversationId,
        compiled: CompiledMessages,
        background_completion: Option<pb::BackgroundTaskCompletionAction>,
    ) -> CommandResult {
        if compiled.delivery == MessageDelivery::Ignore {
            return CommandResult::Applied;
        }
        let active = self
            .inner
            .current
            .lock()
            .await
            .get(conversation_id)
            .cloned();
        let Some(active) = active else {
            self.inner
                .pending
                .lock()
                .await
                .entry(conversation_id.clone())
                .or_default()
                .push(compiled);
            return CommandResult::RunEnded;
        };
        if compiled
            .target_run_id
            .as_ref()
            .is_some_and(|target| target != &active.run_id)
        {
            return CommandResult::StaleTarget;
        }
        if let Some(action) = background_completion {
            // Forward the typed lifecycle state before submitting messages: the
            // active output consumes it at the matching runtime commit barrier.
            active
                .background_completions
                .lock()
                .insert(compiled.event_id.clone(), action);
        }
        let pending = compiled.clone();
        let result = match compiled.delivery {
            MessageDelivery::Ignore => CommandResult::Applied,
            MessageDelivery::InsertMessages => {
                active
                    .handle
                    .insert_messages(compiled.event_id, compiled.messages)
                    .await
            }
            MessageDelivery::BreakMessages => {
                active
                    .handle
                    .break_messages(compiled.event_id, compiled.messages)
                    .await
            }
        };
        if matches!(result, CommandResult::RunClosing | CommandResult::RunEnded) {
            self.inner
                .pending
                .lock()
                .await
                .entry(conversation_id.clone())
                .or_default()
                .push(pending);
        }
        result
    }

    pub(crate) async fn release(&self, conversation_id: &ConversationId, run_id: &RunId) {
        let mut current = self.inner.current.lock().await;
        if current
            .get(conversation_id)
            .is_some_and(|run| &run.run_id == run_id)
        {
            current.remove(conversation_id);
            self.inner.changed.notify_waiters();
        }
    }

    pub(crate) async fn wait_until_idle(&self, conversation_id: &ConversationId) {
        loop {
            let changed = self.inner.changed.notified();
            tokio::pin!(changed);
            changed.as_mut().enable();
            if !self
                .inner
                .current
                .lock()
                .await
                .contains_key(conversation_id)
            {
                return;
            }
            changed.await;
        }
    }

    pub(crate) async fn take_pending(
        &self,
        conversation_id: &ConversationId,
    ) -> Vec<CompiledMessages> {
        self.inner
            .pending
            .lock()
            .await
            .remove(conversation_id)
            .map(|mut pending| pending.drain().collect())
            .unwrap_or_default()
    }

    pub async fn shutdown(&self) {
        let current = std::mem::take(&mut *self.inner.current.lock().await);
        for active in current.into_values() {
            active.handle.cancel();
        }
    }
}
