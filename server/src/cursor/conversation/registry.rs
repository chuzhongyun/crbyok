//! Maps conversation IDs to active conversation runtimes.

use std::{
    collections::{HashMap, VecDeque},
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
    model::{ConversationId, ModelSpec, RunId},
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
    pub plugins: Option<crate::plugin::PluginRegistry>,
    /// 本地 rules 服务的 md 存储目录;编译请求上下文时合并其中的规则。
    pub local_rules_dir: Option<std::path::PathBuf>,
}

const MAX_QUEUED_COMPLETIONS_PER_CONVERSATION: usize = 64;
const MAX_ORPHANED_SUBAGENTS: usize = 256;
const MAX_CONVERSATION_MODELS: usize = 256;

struct RegistryInner {
    current: Mutex<HashMap<ConversationId, ActiveRun>>,
    pending: Mutex<HashMap<ConversationId, PendingMessages>>,
    transports: parking_lot::Mutex<HashMap<String, RegisteredTransport>>,
    /// Subagent completions waiting for the parent conversation to attach a new transport.
    queued_completions: parking_lot::Mutex<HashMap<String, VecDeque<pb::BackgroundTaskCompletion>>>,
    /// Metadata for running background subagents whose original parent transport has closed.
    orphaned_subagents: parking_lot::Mutex<HashMap<(String, String, String), OrphanedSubagent>>,
    /// Last resolved parent model per conversation id so child subagents can inherit params
    /// even across transport rotations.
    conversation_models: parking_lot::Mutex<HashMap<String, ModelSpec>>,
    next_transport: AtomicU64,
    changed: Notify,
    pub dependencies: ConversationDependencies,
    pub(crate) tasks: TaskGroup,
}

#[derive(Clone)]
struct OrphanedSubagent {
    parent_conversation_id: String,
    title: String,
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
    conversation_id: Option<String>,
    last_model: Option<ModelSpec>,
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
        plugins: Option<crate::plugin::PluginRegistry>,
        local_rules_dir: Option<std::path::PathBuf>,
        tasks: TaskGroup,
    ) -> Self {
        Self {
            inner: Arc::new(RegistryInner {
                current: Mutex::new(HashMap::new()),
                pending: Mutex::new(HashMap::new()),
                transports: parking_lot::Mutex::new(HashMap::new()),
                queued_completions: parking_lot::Mutex::new(HashMap::new()),
                orphaned_subagents: parking_lot::Mutex::new(HashMap::new()),
                conversation_models: parking_lot::Mutex::new(HashMap::new()),
                next_transport: AtomicU64::new(1),
                changed: Notify::new(),
                dependencies: ConversationDependencies {
                    store,
                    provider,
                    compiler,
                    web_cache,
                    plugins,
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
                conversation_id: handle.conversation_id().map(str::to_owned),
                last_model: None,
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

    pub(crate) fn bind_conversation(&self, request_id: &str, conversation_id: &str) {
        let handle = {
            let mut transports = self.inner.transports.lock();
            let Some(transport) = transports.get_mut(request_id) else {
                return;
            };
            transport.conversation_id = Some(conversation_id.to_owned());
            transport.handle.clone()
        };
        let queued = self
            .inner
            .queued_completions
            .lock()
            .remove(conversation_id)
            .map(|queue| queue.into_iter().collect::<Vec<_>>())
            .unwrap_or_default();
        if !queued.is_empty() {
            self.send_background_notifications(handle, queued);
        }
    }

    pub(crate) fn record_transport_model(
        &self,
        handle: &TransportHandle,
        conversation_id: &str,
        model: ModelSpec,
    ) {
        if let Some(transport) = self.inner.transports.lock().get_mut(handle.request_id()) {
            transport.last_model = Some(model.clone());
            if transport.conversation_id.is_none() {
                transport.conversation_id = Some(conversation_id.to_owned());
            }
        }
        if handle.parent().is_none() {
            let mut models = self.inner.conversation_models.lock();
            if models.len() >= MAX_CONVERSATION_MODELS && !models.contains_key(conversation_id) {
                if let Some(oldest) = models.keys().next().cloned() {
                    models.remove(&oldest);
                }
            }
            models.insert(conversation_id.to_owned(), model);
        }
    }

    pub(crate) fn parent_model(
        &self,
        handle: &TransportHandle,
        request: &pb::AgentRunRequest,
    ) -> Option<ModelSpec> {
        if let Some(parent) = handle.parent() {
            if let Some(model) = self
                .inner
                .transports
                .lock()
                .get(&parent.request_id)
                .and_then(|transport| transport.last_model.clone())
            {
                return Some(model);
            }
        }
        if handle.parent().is_some() || request.subagent_type_name.is_some() {
            if let Some(group_id) = request
                .conversation_group_id
                .as_deref()
                .filter(|id| !id.is_empty())
            {
                if let Some(model) = self.inner.conversation_models.lock().get(group_id).cloned() {
                    return Some(model);
                }
            }
        }
        None
    }

    /// Suppresses any pending background subagent notifications belonging to a
    /// cancelled parent turn so stale completions do not wake a new loop.
    pub(crate) fn cancel_transport_subagents(&self, request_id: &str) {
        let conversation_id = {
            let mut transports = self.inner.transports.lock();
            let Some(transport) = transports.get_mut(request_id) else {
                return;
            };
            for child in transport.subagents.values_mut() {
                child.notified = true;
            }
            transport.conversation_id.clone()
        };
        if let Some(conversation_id) = conversation_id {
            self.inner
                .queued_completions
                .lock()
                .remove(&conversation_id);
            self.inner
                .orphaned_subagents
                .lock()
                .retain(|_, entry| entry.parent_conversation_id != conversation_id);
        }
    }

    pub(crate) fn unregister_transport(&self, request_id: &str, id: u64) {
        let removed = {
            let mut transports = self.inner.transports.lock();
            if transports
                .get(request_id)
                .is_some_and(|entry| entry.id == id)
            {
                transports.remove(request_id)
            } else {
                None
            }
        };
        if let Some(transport) = removed {
            if let Some(parent_conversation_id) = transport.conversation_id {
                let mut orphaned = self.inner.orphaned_subagents.lock();
                for ((tool_call_id, agent_id), child) in transport.subagents {
                    if child.notified {
                        continue;
                    }
                    let Some(title) = child.title else {
                        continue;
                    };
                    if orphaned.len() >= MAX_ORPHANED_SUBAGENTS {
                        if let Some(key) = orphaned.keys().next().cloned() {
                            orphaned.remove(&key);
                        }
                    }
                    orphaned.insert(
                        (request_id.to_owned(), tool_call_id, agent_id),
                        OrphanedSubagent {
                            parent_conversation_id: parent_conversation_id.clone(),
                            title,
                        },
                    );
                }
            }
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
            if let Some(transport) = transports.get_mut(&parent.request_id) {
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
            } else {
                // Original parent transport already closed: forward cross-transport
                // to the newest active transport for the same conversation, or queue
                // until the next transport binds to that conversation.
                let orphan = self.inner.orphaned_subagents.lock().remove(&(
                    parent.request_id.clone(),
                    parent.tool_call_id.clone(),
                    agent_id.to_owned(),
                ));
                if let Some(orphan) = orphan {
                    let completion = pb::BackgroundTaskCompletion {
                        task_id: parent.tool_call_id.clone(),
                        kind: pb::BackgroundTaskKind::Subagent as i32,
                        status: status as i32,
                        title: orphan.title,
                        reason: pb::BackgroundTaskCompletionReason::TaskFinished as i32,
                        subagent_id: Some(agent_id.to_owned()),
                        tool_call_id: Some(parent.tool_call_id.clone()),
                        detail: detail.filter(|detail| !detail.is_empty()),
                        ..Default::default()
                    };
                    let replacement = transports
                        .values()
                        .filter(|entry| {
                            entry.conversation_id.as_deref()
                                == Some(orphan.parent_conversation_id.as_str())
                                && entry.handle.accepting_appends()
                        })
                        .max_by_key(|entry| entry.id)
                        .map(|entry| entry.handle.clone());
                    if let Some(target_handle) = replacement {
                        Some((target_handle, completion))
                    } else {
                        let mut queued = self.inner.queued_completions.lock();
                        let queue = queued.entry(orphan.parent_conversation_id).or_default();
                        if queue.len() >= MAX_QUEUED_COMPLETIONS_PER_CONVERSATION {
                            queue.pop_front();
                        }
                        queue.push_back(completion);
                        None
                    }
                } else {
                    None
                }
            }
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
        self.send_background_notifications(parent, vec![completion]);
    }

    fn send_background_notifications(
        &self,
        parent: TransportHandle,
        completions: Vec<pb::BackgroundTaskCompletion>,
    ) {
        if completions.is_empty() {
            return;
        }
        self.inner
            .tasks
            .spawn("transport.background_notification", async move {
                let _ = parent
                    .command(TransportCommand::BackgroundCompletion {
                        action: pb::BackgroundTaskCompletionAction { completions },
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

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use tokio::sync::mpsc;

    use super::*;
    use crate::{
        cursor::{
            services::observability::CursorTraceRecorder,
            transport::{OutputHub, TransportParent},
        },
        model::{ModelLatency, ReasoningSpec},
        provider::Provider,
        search::WebCache,
        storage::Store,
    };

    struct DummyProvider;

    impl Provider for DummyProvider {
        fn stream(
            &self,
            _invocation: crate::model::ModelInvocation,
            _cancellation: tokio_util::sync::CancellationToken,
        ) -> crate::provider::ProviderStream {
            unreachable!()
        }
    }

    fn make_handle(request_id: &str) -> (TransportHandle, mpsc::Receiver<TransportCommand>) {
        let (tx, rx) = mpsc::channel(16);
        let handle = TransportHandle::new(
            request_id.into(),
            tx,
            Arc::new(OutputHub::default()),
            CursorTraceRecorder::detached(),
            Default::default(),
        );
        (handle, rx)
    }

    #[tokio::test]
    async fn cross_transport_forwarding_queues_and_delivers_on_next_transport_bind() {
        let store = Store::connect("sqlite::memory:").await.unwrap();
        let registry = ConversationRegistry::new(
            store,
            Arc::new(DummyProvider),
            PromptCompiler::new(crate::cursor::prompting::PromptAssets::embedded().unwrap()),
            WebCache::default(),
            None,
            None,
            TaskGroup::new("test"),
        );

        let (parent1, _rx1) = make_handle("req-parent-1");
        let (child, _rx_child) = make_handle("req-child-1");
        child
            .set_parent(TransportParent {
                request_id: "req-parent-1".into(),
                tool_call_id: "tool-bg-1".into(),
            })
            .unwrap();
        child.set_conversation_id("agent-1").unwrap();

        registry.inner.transports.lock().insert(
            "req-parent-1".into(),
            RegisteredTransport {
                id: 1,
                handle: parent1.clone(),
                conversation_id: Some("conv-root".into()),
                last_model: None,
                subagents: HashMap::new(),
            },
        );
        registry.record_transport_model(
            &parent1,
            "conv-root",
            ModelSpec {
                model_id: "claude-sonnet".into(),
                display_name: None,
                reasoning: ReasoningSpec {
                    enabled: true,
                    effort: Some("max".into()),
                    budget_tokens: None,
                },
                latency: ModelLatency::Fast,
                latency_explicit: true,
                max_output_tokens: None,
                compact_at: None,
                context_window_tokens: Some(1_000_000),
                supports_image_generation: false,
                extra_params: serde_json::json!({}),
            },
        );

        // Parent registers a background subagent, then closes before the child finishes.
        let task_call = pb::ToolCall {
            tool_call_id: Some("tool-bg-1".into()),
            tool: Some(pb::tool_call::Tool::TaskToolCall(pb::TaskToolCall {
                args: Some(pb::TaskArgs {
                    description: "Index repo".into(),
                    ..Default::default()
                }),
                result: Some(pb::TaskResult {
                    result: Some(pb::task_result::Result::Success(pb::TaskSuccess {
                        agent_id: Some("agent-1".into()),
                        is_background: true,
                        ..Default::default()
                    })),
                }),
                ..Default::default()
            })),
            ..Default::default()
        };
        registry.record_background_subagent(&parent1, &task_call);
        registry.unregister_transport("req-parent-1", 1);

        // Child can still inherit parent's model params via conversation_group_id.
        let inherited = registry
            .parent_model(
                &child,
                &pb::AgentRunRequest {
                    conversation_group_id: Some("conv-root".into()),
                    ..Default::default()
                },
            )
            .expect("inherited model");
        assert_eq!(inherited.reasoning.effort.as_deref(), Some("max"));
        assert_eq!(inherited.latency, ModelLatency::Fast);
        assert_eq!(inherited.context_window_tokens, Some(1_000_000));

        // Child finishes while no parent transport is connected -> queued by conversation_id.
        registry.child_finished(
            &child,
            &RunFinish::TurnCompleted {
                background_pending: false,
                conversation_state: Box::default(),
                final_text: "subagent summary".into(),
            },
        );

        // Next transport binds to the same conversation -> queued completion is forwarded!
        let (parent2, mut rx2) = make_handle("req-parent-2");
        registry.inner.transports.lock().insert(
            "req-parent-2".into(),
            RegisteredTransport {
                id: 2,
                handle: parent2,
                conversation_id: None,
                last_model: None,
                subagents: HashMap::new(),
            },
        );
        registry.bind_conversation("req-parent-2", "conv-root");

        let cmd = tokio::time::timeout(std::time::Duration::from_secs(2), rx2.recv())
            .await
            .expect("queued completion should be delivered")
            .expect("channel open");
        let TransportCommand::BackgroundCompletion { action } = cmd else {
            panic!("expected BackgroundCompletion command");
        };
        assert_eq!(action.completions.len(), 1);
        assert_eq!(action.completions[0].title, "Index repo");
        assert_eq!(
            action.completions[0].detail.as_deref(),
            Some("subagent summary")
        );
    }
}
