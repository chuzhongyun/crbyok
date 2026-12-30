//! Records provider requests, responses, usage, and timing.
//!
//! Recording is telemetry, not control flow. The provider stream must never
//! wait for SQLite while it is reading the upstream response, so everything
//! that happens per event or per chunk stays in memory and reaches the store
//! through a bounded channel drained by a dedicated writer task. When that
//! channel is full the payload detail is dropped, but the summary counters
//! (bytes, event count, usage, timings) are exact: they are flushed with the
//! final `Finish` message.
use std::{
    sync::{
        atomic::{AtomicBool, AtomicI64, AtomicU64, Ordering},
        Arc,
    },
    time::Instant,
};

use bytes::Bytes;
use tokio::sync::{mpsc, oneshot, Mutex};

use crate::{
    model::{NewLlmCall, Usage},
    storage::{BufferedLlmChunk, Store},
    Error, Result,
};

use super::{is_valid_response_event, FinishReason, ModelEvent};

/// How many telemetry messages may wait for the writer. Chunks are already
/// coalesced into batches, so this bounds memory without touching the hot path.
const TELEMETRY_CAPACITY: usize = 64;

pub(crate) fn recorded_headers(
    config: &crate::config::ProviderConfig,
    defaults: &[(&str, &str)],
) -> serde_json::Value {
    let mut output = serde_json::Map::new();
    for (name, value) in defaults {
        output.insert((*name).into(), (*value).into());
    }
    for (name, value) in &config.custom_headers {
        if crate::model::is_sensitive_header(name.as_str()) {
            continue;
        }
        if let Ok(value) = value.to_str() {
            output.insert(name.as_str().into(), value.into());
        }
    }
    serde_json::Value::Object(output)
}

#[derive(Clone)]
pub struct CallRecorder {
    inner: Arc<Inner>,
}

pub(crate) struct CancelOnDrop {
    recorder: CallRecorder,
}

impl Drop for CancelOnDrop {
    fn drop(&mut self) {
        if self.recorder.is_finished() {
            return;
        }
        let recorder = self.recorder.clone();
        let Ok(runtime) = tokio::runtime::Handle::try_current() else {
            tracing::warn!(
                call_id = recorder.call_id(),
                "unfinished LLM call dropped outside Tokio runtime"
            );
            return;
        };
        runtime.spawn(async move {
            if let Err(error) = recorder.cancelled().await {
                tracing::warn!(call_id = recorder.call_id(), %error, "failed to mark dropped LLM call cancelled");
            }
        });
    }
}

struct Inner {
    store: Store,
    base_call: NewLlmCall,
    detailed: bool,
    attempt: Mutex<AttemptState>,
    finish_guard: Mutex<()>,
    next_generation: AtomicU64,
    finished: AtomicBool,
    telemetry: mpsc::Sender<Telemetry>,
}

struct AttemptState {
    call_id: String,
    started: Instant,
    next_chunk: AtomicI64,
    chunks: ChunkBuffer,
    first_text_at_ms: Option<i64>,
    first_valid_response_at_ms: Option<i64>,
    usage: Option<Usage>,
    /// Chunk bytes and events whose payload could not be queued. They are
    /// still counted in the call summary at finish.
    dropped_bytes: i64,
    dropped_events: i64,
    redaction: Option<crate::redaction::RedactionAudit>,
    redaction_restore: Option<crate::redaction::RestoreHandle>,
}

impl AttemptState {
    fn new(call_id: String) -> Self {
        Self {
            call_id,
            started: Instant::now(),
            next_chunk: AtomicI64::new(0),
            chunks: ChunkBuffer::default(),
            first_text_at_ms: None,
            first_valid_response_at_ms: None,
            usage: None,
            dropped_bytes: 0,
            dropped_events: 0,
            redaction: None,
            redaction_restore: None,
        }
    }
}

#[derive(Default)]
struct ChunkBuffer {
    chunks: Vec<BufferedLlmChunk>,
    bytes: usize,
    first_chunk_at: Option<Instant>,
    generation: u64,
}

const MAX_BUFFERED_CHUNKS: usize = 32;
const MAX_BUFFERED_BYTES: usize = 256 * 1024;
const MAX_BUFFER_AGE: std::time::Duration = std::time::Duration::from_millis(50);

enum Telemetry {
    Headers {
        call_id: String,
        elapsed_ms: i64,
        status: u16,
    },
    Chunks {
        call_id: String,
        chunks: Vec<BufferedLlmChunk>,
        detailed: bool,
    },
    /// Boxed because the final update carries the acknowledgment channel and
    /// every summary field; without the indirection one enum slot would be
    /// nine times the size of a chunk batch.
    Finish(Box<FinishTelemetry>),
}

struct FinishTelemetry {
    call_id: String,
    status: String,
    reason: Option<String>,
    elapsed_ms: i64,
    error_kind: Option<String>,
    error_message: Option<String>,
    first_valid_response_at_ms: Option<i64>,
    first_text_at_ms: Option<i64>,
    usage: Option<Usage>,
    dropped_bytes: i64,
    dropped_events: i64,
    redaction: Option<crate::redaction::RedactionAudit>,
    done: oneshot::Sender<Result<()>>,
}

impl CallRecorder {
    pub async fn start(store: Store, call: NewLlmCall) -> Result<Self> {
        Self::start_routed(store, call, None).await
    }
    pub(crate) async fn start_routed(
        store: Store,
        mut call: NewLlmCall,
        route: Option<&str>,
    ) -> Result<Self> {
        call.detailed = store.capture_details().await?;
        store.start_routed_call(&call, route).await?;
        let (telemetry, receiver) = mpsc::channel(TELEMETRY_CAPACITY);
        tokio::spawn(run_writer(store.clone(), receiver));
        Ok(Self {
            inner: Arc::new(Inner {
                store,
                base_call: call.clone(),
                detailed: call.detailed,
                attempt: Mutex::new(AttemptState::new(call.call_id.clone())),
                finish_guard: Mutex::new(()),
                next_generation: AtomicU64::new(0),
                finished: AtomicBool::new(false),
                telemetry,
            }),
        })
    }

    pub fn detailed(&self) -> bool {
        self.inner.detailed
    }

    pub fn is_finished(&self) -> bool {
        self.inner.finished.load(Ordering::Acquire)
    }

    pub(crate) fn cancel_on_drop(&self) -> CancelOnDrop {
        CancelOnDrop {
            recorder: self.clone(),
        }
    }

    /// Persists the request that was serialized once for the HTTP call. This
    /// happens before the network request and is the only direct write on the
    /// request path.
    pub async fn request(&self, headers: serde_json::Value, body: Bytes) -> Result<()> {
        let attempt = self.inner.attempt.lock().await;
        if self.is_finished() {
            return Ok(());
        }
        let body_json = match std::str::from_utf8(&body) {
            Ok(body) => body,
            Err(_) => {
                // A plugin may upload arbitrary bytes. Recording is telemetry:
                // an unrepresentable body must not fail the request.
                tracing::debug!(call_id = %attempt.call_id, "provider request body is not UTF-8; not recorded");
                return Ok(());
            }
        };
        self.inner
            .store
            .record_llm_request(&attempt.call_id, &headers, body_json, self.inner.detailed)
            .await
    }

    pub async fn response_headers(&self, status: u16) -> Result<()> {
        let attempt = self.inner.attempt.lock().await;
        if self.is_finished() {
            return Ok(());
        }
        let message = Telemetry::Headers {
            call_id: attempt.call_id.clone(),
            elapsed_ms: elapsed_ms(attempt.started),
            status,
        };
        drop(attempt);
        self.send_observation(message);
        Ok(())
    }

    pub async fn response_chunk(&self, data: &[u8]) -> Result<()> {
        let mut attempt = self.inner.attempt.lock().await;
        if self.is_finished() {
            return Ok(());
        }
        let seq = attempt.next_chunk.fetch_add(1, Ordering::Relaxed);
        let schedule_flush = if attempt.chunks.chunks.is_empty() {
            attempt.chunks.generation = self
                .inner
                .next_generation
                .fetch_add(1, Ordering::Relaxed)
                .wrapping_add(1);
            attempt.chunks.first_chunk_at = Some(Instant::now());
            Some(attempt.chunks.generation)
        } else {
            None
        };
        attempt.chunks.bytes += data.len();
        let elapsed = elapsed_ms(attempt.started);
        attempt.chunks.chunks.push(if self.inner.detailed {
            BufferedLlmChunk::new(seq, elapsed, data)
        } else {
            BufferedLlmChunk::metrics(seq, elapsed, data.len())
        });
        let expired = attempt
            .chunks
            .first_chunk_at
            .is_some_and(|started| started.elapsed() >= MAX_BUFFER_AGE);
        if attempt.chunks.chunks.len() >= MAX_BUFFERED_CHUNKS
            || attempt.chunks.bytes >= MAX_BUFFERED_BYTES
            || expired
        {
            self.flush_locked(&mut attempt);
        }
        drop(attempt);
        if let Some(generation) = schedule_flush {
            let recorder = self.clone();
            tokio::spawn(async move {
                tokio::time::sleep(MAX_BUFFER_AGE).await;
                recorder.flush_generation(generation).await;
            });
        }
        Ok(())
    }

    /// Updates in-memory telemetry. No store write can block the provider
    /// stream here; usage and timings travel with the final `Finish` message.
    pub async fn event(&self, event: &ModelEvent) -> Result<()> {
        let mut attempt = self.inner.attempt.lock().await;
        if self.is_finished() {
            return Ok(());
        }
        if is_valid_response_event(event) && attempt.first_valid_response_at_ms.is_none() {
            attempt.first_valid_response_at_ms = Some(elapsed_ms(attempt.started));
        }
        match event {
            ModelEvent::TextDelta(delta) if !delta.trim().is_empty() => {
                if attempt.first_text_at_ms.is_none() {
                    attempt.first_text_at_ms = Some(elapsed_ms(attempt.started));
                }
            }
            ModelEvent::Usage(usage) => attempt.usage = Some(*usage),
            _ => {}
        }
        Ok(())
    }

    pub async fn usage(&self, usage: Usage) -> Result<()> {
        let mut attempt = self.inner.attempt.lock().await;
        attempt.usage = Some(usage);
        Ok(())
    }

    pub async fn set_redaction(&self, audit: crate::redaction::RedactionAudit) {
        let mut attempt = self.inner.attempt.lock().await;
        attempt.redaction = Some(audit);
        attempt.redaction_restore = None;
    }

    pub(crate) async fn set_redaction_tracking(
        &self,
        audit: Option<crate::redaction::RedactionAudit>,
        restore: Option<crate::redaction::RestoreHandle>,
    ) {
        let mut attempt = self.inner.attempt.lock().await;
        attempt.redaction = audit;
        attempt.redaction_restore = restore;
    }

    pub async fn completed(&self, reason: FinishReason) -> Result<()> {
        self.finish("completed", Some(finish_reason(reason)), None, None)
            .await
    }

    pub async fn failed(&self, error: &crate::Error) -> Result<()> {
        self.finish(
            "error",
            None,
            Some(error_kind(error)),
            Some(&error.to_string()),
        )
        .await
    }

    pub async fn cancelled(&self) -> Result<()> {
        self.finish("cancelled", None, None, None).await
    }

    async fn finish(
        &self,
        status: &str,
        reason: Option<&str>,
        error_kind: Option<&str>,
        error_message: Option<&str>,
    ) -> Result<()> {
        let _finish = self.inner.finish_guard.lock().await;
        if self.is_finished() {
            return Ok(());
        }
        let mut attempt = self.inner.attempt.lock().await;
        self.flush_locked(&mut attempt);
        let redaction = match attempt.redaction_restore.take() {
            Some(handle) => handle.finalize_audit(attempt.redaction.take()),
            None => attempt.redaction.take(),
        };
        let (done, acked) = oneshot::channel();
        let message = Telemetry::Finish(Box::new(FinishTelemetry {
            call_id: attempt.call_id.clone(),
            status: status.into(),
            reason: reason.map(str::to_owned),
            elapsed_ms: elapsed_ms(attempt.started),
            error_kind: error_kind.map(str::to_owned),
            error_message: error_message.map(str::to_owned),
            first_valid_response_at_ms: attempt.first_valid_response_at_ms,
            first_text_at_ms: attempt.first_text_at_ms,
            usage: attempt.usage,
            dropped_bytes: attempt.dropped_bytes,
            dropped_events: attempt.dropped_events,
            redaction,
            done,
        }));
        drop(attempt);
        self.inner
            .telemetry
            .send(message)
            .await
            .map_err(|_| Error::Store("LLM telemetry writer stopped".into()))?;
        acked
            .await
            .map_err(|_| Error::Store("LLM telemetry writer dropped the final update".into()))??;
        self.inner.finished.store(true, Ordering::Release);
        Ok(())
    }

    async fn flush_generation(&self, generation: u64) {
        let mut attempt = self.inner.attempt.lock().await;
        if attempt.chunks.generation == generation {
            self.flush_locked(&mut attempt);
        }
    }

    /// Queues buffered chunks without waiting for the writer. On back-pressure
    /// the payload detail is dropped and only the counters are kept.
    fn flush_locked(&self, attempt: &mut AttemptState) {
        let buffer = &mut attempt.chunks;
        if buffer.chunks.is_empty() {
            return;
        }
        let chunks = std::mem::take(&mut buffer.chunks);
        buffer.bytes = 0;
        buffer.first_chunk_at = None;
        let message = Telemetry::Chunks {
            call_id: attempt.call_id.clone(),
            chunks,
            detailed: self.inner.detailed,
        };
        if let Err(error) = self.inner.telemetry.try_send(message) {
            let dropped = match error {
                mpsc::error::TrySendError::Full(Telemetry::Chunks { chunks, .. })
                | mpsc::error::TrySendError::Closed(Telemetry::Chunks { chunks, .. }) => chunks,
                _ => Vec::new(),
            };
            attempt.dropped_bytes = attempt.dropped_bytes.saturating_add(
                dropped
                    .iter()
                    .map(|chunk| chunk.byte_count as i64)
                    .sum::<i64>(),
            );
            attempt.dropped_events = attempt.dropped_events.saturating_add(dropped.len() as i64);
        }
    }

    fn send_observation(&self, message: Telemetry) {
        if let Err(error) = self.inner.telemetry.try_send(message) {
            tracing::debug!(%error, "LLM telemetry observation dropped under back-pressure");
        }
    }

    fn call_id(&self) -> String {
        self.inner
            .attempt
            .try_lock()
            .map(|attempt| attempt.call_id.clone())
            .unwrap_or_else(|_| self.inner.base_call.call_id.clone())
    }
}

async fn run_writer(store: Store, mut telemetry: mpsc::Receiver<Telemetry>) {
    while let Some(message) = telemetry.recv().await {
        match message {
            Telemetry::Headers {
                call_id,
                elapsed_ms,
                status,
            } => {
                if let Err(error) = store
                    .record_llm_response_headers(&call_id, elapsed_ms, status)
                    .await
                {
                    tracing::warn!(call_id, %error, "failed to record provider response headers");
                }
            }
            Telemetry::Chunks {
                call_id,
                chunks,
                detailed,
            } => {
                if let Err(error) = store.record_llm_chunks(&call_id, &chunks, detailed).await {
                    tracing::warn!(call_id, %error, "failed to record provider response chunks");
                }
            }
            Telemetry::Finish(finish) => {
                let FinishTelemetry {
                    call_id,
                    status,
                    reason,
                    elapsed_ms,
                    error_kind,
                    error_message,
                    first_valid_response_at_ms,
                    first_text_at_ms,
                    usage,
                    dropped_bytes,
                    dropped_events,
                    redaction,
                    done,
                } = *finish;
                let result = async {
                    if let Some(usage) = usage {
                        store.record_llm_usage(&call_id, usage).await?;
                    }
                    if let Some(redaction) = redaction {
                        store.record_llm_redaction(&call_id, &redaction).await?;
                    }
                    if let Some(at_ms) = first_valid_response_at_ms {
                        store
                            .record_llm_first_valid_response(&call_id, at_ms)
                            .await?;
                    }
                    if let Some(at_ms) = first_text_at_ms {
                        store.record_llm_first_text(&call_id, at_ms).await?;
                    }
                    if dropped_bytes > 0 || dropped_events > 0 {
                        store
                            .record_llm_chunk_totals(&call_id, dropped_bytes, dropped_events)
                            .await?;
                    }
                    store
                        .finish_llm_call(
                            &call_id,
                            &status,
                            reason.as_deref(),
                            elapsed_ms,
                            error_kind.as_deref(),
                            error_message.as_deref(),
                        )
                        .await
                }
                .await;
                let _ = done.send(result);
                return;
            }
        }
    }
}

fn elapsed_ms(started: Instant) -> i64 {
    started.elapsed().as_millis().min(i64::MAX as u128) as i64
}

fn finish_reason(reason: FinishReason) -> &'static str {
    match reason {
        FinishReason::Stop => "stop",
        FinishReason::Length => "length",
        FinishReason::ToolUse => "tool_use",
    }
}

fn error_kind(error: &crate::Error) -> &'static str {
    match error {
        crate::Error::Provider(_) | crate::Error::Http(_) => "provider",
        crate::Error::Cancelled => "cancelled",
        crate::Error::Database(_) | crate::Error::Store(_) => "store",
        _ => "internal",
    }
}

#[cfg(test)]
mod tests {
    use crate::model::{
        ModelConfigInput, ModelType, NewLlmCall, ProviderType, OPENAI_CHAT_ENDPOINT,
    };

    use super::*;

    #[tokio::test]
    async fn dropping_an_unfinished_call_guard_marks_the_call_cancelled() {
        let directory = tempfile::tempdir().unwrap();
        let store = Store::connect(&format!(
            "sqlite://{}",
            directory.path().join("test.db").display()
        ))
        .await
        .unwrap();
        let model = store
            .create_model(&ModelConfigInput {
                sort_order: 0,
                display_name: "Test Model".into(),
                group_name: None,
                visible_clients: None,
                model_type: ModelType::OpenAi,
                base_url: "https://example.com/v1/chat/completions".into(),
                use_full_url: true,
                api_key: Some("test-key".into()),
                clear_credential: false,
                tooltip_data: "Test Model".into(),
                model_id: "test-model".into(),
                reasoning_effort: None,
                supported_reasoning_levels: None,
                openai_endpoint: OPENAI_CHAT_ENDPOINT.into(),
                openai_extra_params_enabled: false,
                openai_extra_params: serde_json::json!({}),
                custom_headers_enabled: false,
                custom_headers: serde_json::json!({}),
                anthropic_extra_params_enabled: false,
                anthropic_extra_params: serde_json::json!({}),
                context_window_tokens: None,
                max_completion_tokens: None,
                anthropic_max_tokens: None,
                anthropic_thinking_effort: None,
                thinking_budget_tokens: None,
                preset_context: None,
                preset_effort: None,
                preset_fast: None,
            })
            .await
            .unwrap();
        let recorder = CallRecorder::start(
            store.clone(),
            NewLlmCall {
                call_id: "cancel-on-drop".into(),
                run_id: "run".into(),
                conversation_id: "conversation".into(),
                provider_call_index: 0,
                model_hash: model.id,
                provider_type: ProviderType::OpenAiChat,
                provider_url: "https://example.com".into(),
                request_type: ProviderType::OpenAiChat,
                request_url: "https://example.com/v1/chat/completions".into(),
                model_id: "test-model".into(),
                display_name: "Test Model".into(),
                reasoning_effort: None,
                fast: false,
                message_count: 1,
                tool_count: 0,
                detailed: false,
            },
        )
        .await
        .unwrap();

        drop(recorder.cancel_on_drop());

        let deadline = tokio::time::Instant::now() + std::time::Duration::from_secs(1);
        loop {
            let status: String =
                sqlx::query_scalar("SELECT status FROM llm_calls WHERE call_id = ?")
                    .bind("cancel-on-drop")
                    .fetch_one(store.pool())
                    .await
                    .unwrap();
            if status == "cancelled" {
                break;
            }
            assert!(
                tokio::time::Instant::now() < deadline,
                "unfinished recorder stayed running after its stream was dropped"
            );
            tokio::task::yield_now().await;
        }
    }

    #[tokio::test]
    async fn usage_and_timings_are_flushed_with_the_finish_message() {
        let directory = tempfile::tempdir().unwrap();
        let store = Store::connect(&format!(
            "sqlite://{}",
            directory.path().join("test.db").display()
        ))
        .await
        .unwrap();
        store.set_detailed_logging(true).await.unwrap();
        let recorder = CallRecorder::start(
            store.clone(),
            NewLlmCall {
                call_id: "summary-flush".into(),
                run_id: "run".into(),
                conversation_id: "conversation".into(),
                provider_call_index: 0,
                model_hash: "model".into(),
                provider_type: ProviderType::OpenAiChat,
                provider_url: "https://example.com".into(),
                request_type: ProviderType::OpenAiChat,
                request_url: "https://example.com/v1/chat/completions".into(),
                model_id: "test-model".into(),
                display_name: "Test Model".into(),
                reasoning_effort: None,
                fast: false,
                message_count: 1,
                tool_count: 0,
                detailed: false,
            },
        )
        .await
        .unwrap();

        recorder
            .request(
                serde_json::json!({"content-type": "application/json"}),
                Bytes::from_static(br#"{"model":"test-model","stream":true}"#),
            )
            .await
            .unwrap();
        recorder.response_headers(200).await.unwrap();
        recorder.event(&ModelEvent::TextStart).await.unwrap();
        recorder
            .event(&ModelEvent::TextDelta("hello".into()))
            .await
            .unwrap();
        recorder
            .event(&ModelEvent::Usage(Usage {
                input_tokens: Some(7),
                context_input_tokens: Some(7),
                output_tokens: Some(3),
                total_tokens: Some(10),
                ..Usage::default()
            }))
            .await
            .unwrap();
        recorder.completed(FinishReason::Stop).await.unwrap();

        let call = store.llm_call("summary-flush").await.unwrap().unwrap();
        assert_eq!(call.status, "completed");
        assert_eq!(call.input_tokens, Some(7));
        assert_eq!(call.output_tokens, Some(3));
        assert_eq!(call.http_status, Some(200));
        assert!(call.first_valid_response_at_ms.is_some());
        assert!(call.first_text_at_ms.is_some());
    }

    #[tokio::test]
    async fn redaction_restore_counts_persist_on_error_and_cancel_on_drop() {
        use futures_util::StreamExt;

        use crate::{
            model::{
                ContentPart, ModelInvocation, ModelRequest, ModelSpec, ProjectedContent,
                ProjectedMessage, PromptSpec, Role,
            },
            provider::ProviderStream,
            redaction::{RedactionDecision, RedactionEngine, RedactionSettings},
        };

        let directory = tempfile::tempdir().unwrap();
        let store = Store::connect(&format!(
            "sqlite://{}",
            directory.path().join("redaction-finish.db").display()
        ))
        .await
        .unwrap();
        let engine = RedactionEngine::new();
        let settings = RedactionSettings {
            enabled: true,
            mask_secrets: true,
            ..Default::default()
        };
        let secret = "sk-proj-AbCdEf1234567890GhIjKlMnOpQrStUv";
        let inv = ModelInvocation {
            call_id: "err-call".into(),
            run_id: "run".into(),
            conversation_id: "conv".into(),
            provider_call_index: 0,
            request: Arc::new(ModelRequest::new(
                PromptSpec {
                    instructions: String::new(),
                    tools: Vec::new(),
                },
                ModelSpec::new("test-model"),
                vec![ProjectedMessage {
                    message_id: "m1".into(),
                    role: Role::User,
                    content: ProjectedContent::Parts(vec![ContentPart::Text {
                        text: format!("Key is {secret}"),
                    }]),
                }],
            )),
        };
        let RedactionDecision::Proceed {
            invocation: masked,
            audit,
        } = engine.evaluate_invocation(&settings, inv).await
        else {
            panic!("expected proceed");
        };
        let ProjectedContent::Parts(parts) = &masked.request.history[0].content else {
            panic!("expected parts");
        };
        let ContentPart::Text { text } = &parts[0] else {
            panic!("expected text");
        };
        let placeholder = text.strip_prefix("Key is ").unwrap().to_owned();

        let make_call = |call_id: &str| NewLlmCall {
            call_id: call_id.into(),
            run_id: "run".into(),
            conversation_id: "conv".into(),
            provider_call_index: 0,
            model_hash: "model".into(),
            provider_type: ProviderType::OpenAiChat,
            provider_url: "https://example.com".into(),
            request_type: ProviderType::OpenAiChat,
            request_url: "https://example.com/v1/chat/completions".into(),
            model_id: "test-model".into(),
            display_name: "Test Model".into(),
            reasoning_effort: None,
            fast: false,
            message_count: 1,
            tool_count: 0,
            detailed: false,
        };

        // 1) Error path: stream yields one restored delta then fails.
        let err_recorder = CallRecorder::start(store.clone(), make_call("err-call"))
            .await
            .unwrap();
        let source: ProviderStream = Box::pin(futures_util::stream::iter(vec![
            Ok(ModelEvent::TextDelta(format!("Echo {placeholder}."))),
            Err(Error::Provider("upstream reset".into())),
        ]));
        let (mut stream, handle) = engine.wrap_restore_stream(source);
        err_recorder
            .set_redaction_tracking(audit.clone(), Some(handle))
            .await;
        let first = stream.next().await.unwrap().unwrap();
        assert!(matches!(first, ModelEvent::TextDelta(s) if s == format!("Echo {secret}.")));
        let err = stream.next().await.unwrap().unwrap_err();
        err_recorder.failed(&err).await.unwrap();

        let err_saved = store.llm_call("err-call").await.unwrap().unwrap();
        assert_eq!(err_saved.status, "error");
        let err_audit = err_saved.redaction.expect("redaction audit saved on error");
        assert_eq!(err_audit.restored, 1);
        assert_eq!(err_audit.items[0].restored, 1);

        // 2) CancelOnDrop path: stream yields one restored delta then guard is dropped.
        let cancel_recorder = CallRecorder::start(store.clone(), make_call("cancel-call"))
            .await
            .unwrap();
        let guard = cancel_recorder.cancel_on_drop();
        let source: ProviderStream = Box::pin(futures_util::stream::iter(vec![Ok(
            ModelEvent::TextDelta(format!("Again {placeholder}.")),
        )]));
        let (mut stream, handle) = engine.wrap_restore_stream(source);
        cancel_recorder
            .set_redaction_tracking(audit, Some(handle))
            .await;
        let first = stream.next().await.unwrap().unwrap();
        assert!(matches!(first, ModelEvent::TextDelta(s) if s == format!("Again {secret}.")));
        drop(guard);

        let deadline = tokio::time::Instant::now() + std::time::Duration::from_secs(1);
        loop {
            let saved = store.llm_call("cancel-call").await.unwrap().unwrap();
            if saved.status == "cancelled" {
                let cancel_audit = saved.redaction.expect("redaction audit saved on cancel");
                assert_eq!(cancel_audit.restored, 1);
                assert_eq!(cancel_audit.items[0].restored, 1);
                break;
            }
            assert!(
                tokio::time::Instant::now() < deadline,
                "cancelled recorder did not finish in time"
            );
            tokio::task::yield_now().await;
        }
    }
}
