//! Builds one Run generation and hands it to the Run task.
//!
//! A new generation supersedes the previous one before it is announced: the
//! old Run is cancelled, its in-flight Execs are aborted, and the new task
//! waits for the old generation to finish before it starts committing. This is
//! the only place `RunGeneration` ownership moves, so no two Runs can believe
//! they own the same transport.

use std::sync::Arc;

use tokio::sync::mpsc;
use tokio::time::Instant;
use tokio_util::sync::CancellationToken;

use crate::{
    cursor::{
        compile,
        protocol::proto::agent::v1 as pb,
        services::{blob_sync::BlobSynchronizer, context_sync::RequestContextSynchronizer},
        tools::{
            codec,
            runtime::CursorToolRuntime,
            tool_call_result::{tool_result_channel, ToolResultSender},
            ToolDispatcher,
        },
        transport::TransportHandle,
    },
    run::RunHandle,
    tasks::TaskGroup,
};

use super::{run_task::spawn_run_request, RUNTIME_ACTION_CAPACITY};
use crate::cursor::conversation::{ConversationDependencies, ConversationRegistry};

#[derive(Clone)]
pub(super) struct RunGeneration {
    pub(super) id: u64,
    pub(super) http_version: Option<&'static str>,
    pub(super) request: pb::AgentRunRequest,
    pub(super) superseded: CancellationToken,
    pub(super) acp_cancel: CancellationToken,
    pub(super) finished: CancellationToken,
    pub(super) run: Arc<parking_lot::Mutex<Option<RunHandle>>>,
    pub(super) results: ToolResultSender,
    pub(super) runtime_actions: mpsc::Sender<compile::RuntimeAction>,
    pub(super) tool_runtime: CursorToolRuntime,
    pub(super) tools: ToolDispatcher,
    pub(super) background_replay: bool,
    pub(super) started_at: Instant,
}

#[allow(clippy::too_many_arguments)]
pub(super) async fn start_generation(
    registry: &ConversationRegistry,
    handle: &TransportHandle,
    dependencies: &ConversationDependencies,
    blob_sync: &BlobSynchronizer,
    context_sync: &RequestContextSynchronizer,
    tool_runtime_factory: &CursorToolRuntime,
    current: &mut Option<RunGeneration>,
    next_generation: &mut u64,
    http_version: Option<&'static str>,
    request: pb::AgentRunRequest,
    background_replay: bool,
    tasks: &TaskGroup,
) {
    let previous_finished = if let Some(previous) = current.take() {
        previous.superseded.cancel();
        if let Some(run) = previous.run.lock().clone() {
            run.cancel();
        }
        for id in previous.tool_runtime.interrupt_for_run_replacement().await {
            let _ = handle.emit(&codec::abort(id));
        }
        Some(previous.finished.clone())
    } else {
        None
    };
    let (results, result_receiver) = tool_result_channel();
    let (runtime_actions, runtime_action_receiver) =
        mpsc::channel::<compile::RuntimeAction>(RUNTIME_ACTION_CAPACITY);
    let tool_runtime = tool_runtime_factory.next_run();
    let finished = CancellationToken::new();
    let superseded = CancellationToken::new();
    let tools = ToolDispatcher::with_results(
        tool_runtime.clone(),
        results.clone(),
        dependencies.store.clone(),
        dependencies.web_cache.clone(),
        tasks.clone(),
    )
    .with_image_channel(handle.clone(), superseded.clone(), finished.clone());
    let generation = RunGeneration {
        acp_cancel: CancellationToken::new(),
        id: *next_generation,
        http_version,
        request: request.clone(),
        superseded,
        finished,
        run: Arc::new(parking_lot::Mutex::new(None)),
        results,
        runtime_actions,
        tool_runtime,
        tools,
        background_replay,
        started_at: Instant::now(),
    };
    *next_generation = next_generation.saturating_add(1);
    *current = Some(generation.clone());
    spawn_run_request(
        registry.clone(),
        handle.clone(),
        request,
        dependencies.clone(),
        blob_sync.clone(),
        context_sync.clone(),
        generation,
        previous_finished,
        result_receiver,
        runtime_action_receiver,
        tasks,
    );
}

pub(super) fn request_with_background_completions(
    previous: &pb::AgentRunRequest,
    completions: Vec<pb::BackgroundTaskCompletion>,
) -> pb::AgentRunRequest {
    let mut request = previous.clone();
    request.action = Some(pb::ConversationAction {
        action: Some(
            pb::conversation_action::Action::BackgroundTaskCompletionAction(
                pb::BackgroundTaskCompletionAction { completions },
            ),
        ),
        ..Default::default()
    });
    request.pre_fetched_blobs.clear();
    request
}
