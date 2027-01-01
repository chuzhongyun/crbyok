//! Subscribes Cursor RunSSE clients to replayable Transport output.
use axum::{
    body::Body,
    http::{header, HeaderValue, Response, StatusCode},
};
use bytes::Bytes;
use std::convert::Infallible;
use tokio::sync::mpsc;
use tokio_stream::StreamExt;

use crate::{
    cursor::{
        protocol::connect::{self, END_STREAM_FLAG},
        services::observability::CursorTraceRecorder,
        transport::{TransportHandle, TransportRegistry},
    },
    Result,
};

pub async fn stream(registry: &TransportRegistry, request_id: &str) -> Result<Response<Body>> {
    let handle = registry.get_or_create(request_id).await?;
    let receiver = handle.subscribe();
    let trace = handle.trace().cloned();
    if let Some(trace) = &trace {
        trace.response_started(StatusCode::OK.as_u16());
    }
    let body_stream = local_body_stream(receiver, handle, trace);
    let mut response = Response::new(Body::from_stream(body_stream));
    *response.status_mut() = StatusCode::OK;
    response.headers_mut().insert(
        header::CONTENT_TYPE,
        HeaderValue::from_static("text/event-stream"),
    );
    response
        .headers_mut()
        .insert(header::CACHE_CONTROL, HeaderValue::from_static("no-cache"));
    response
        .headers_mut()
        .insert("connect-protocol-version", HeaderValue::from_static("1"));
    Ok(response)
}

pub(super) fn local_body_stream(
    mut receiver: mpsc::Receiver<Bytes>,
    handle: TransportHandle,
    trace: Option<CursorTraceRecorder>,
) -> impl tokio_stream::Stream<Item = std::result::Result<Bytes, Infallible>> {
    let guard = LocalRunGuard::new(handle);
    let trace = TraceStreamSink::new(trace, "byok_server");
    async_stream::stream! {
        let mut guard=guard;
        let mut trace=trace;
        while let Some(chunk) = receiver.recv().await {
            let terminal = is_end_stream_frame(&chunk);
            trace.chunk(&chunk);
            if terminal {
                guard.complete();
                trace.finish(end_stream_error(&chunk));
            }
            yield Ok::<Bytes, Infallible>(chunk);
            if terminal {
                return;
            }
        }
        guard.complete();
        trace.finish(None);
    }
}

pub(super) fn is_end_stream_frame(frame: &Bytes) -> bool {
    frame
        .first()
        .is_some_and(|flags| flags & END_STREAM_FLAG != 0)
}

pub(super) fn end_stream_error(frame: &Bytes) -> Option<String> {
    connect::decode_frames(frame)
        .ok()?
        .into_iter()
        .find_map(|(flags, payload)| {
            if flags & END_STREAM_FLAG == 0 {
                return None;
            }
            let value = serde_json::from_slice::<serde_json::Value>(&payload).ok()?;
            let error = value.get("error")?;
            let code = error.get("code").and_then(serde_json::Value::as_str);
            let message = error
                .get("message")
                .and_then(serde_json::Value::as_str)
                .filter(|message| !message.is_empty());
            Some(match (code, message) {
                (Some(code), Some(message)) => format!("{code}: {message}"),
                (Some(code), None) => code.to_string(),
                (None, Some(message)) => message.to_string(),
                (None, None) => error.to_string(),
            })
        })
}

struct LocalRunGuard {
    handle: TransportHandle,
    completed: bool,
}

impl LocalRunGuard {
    fn new(handle: TransportHandle) -> Self {
        Self {
            handle,
            completed: false,
        }
    }

    fn complete(&mut self) {
        self.completed = true;
    }
}

impl Drop for LocalRunGuard {
    fn drop(&mut self) {
        if !self.completed {
            let handle = self.handle.clone();
            tokio::spawn(async move {
                handle.disconnect().await;
            });
        }
    }
}

pub async fn upstream(
    registry: TransportRegistry,
    request_id: String,
    generation: u64,
    response: Response<Body>,
    trace: Option<CursorTraceRecorder>,
) -> Response<Body> {
    let (parts, body) = response.into_parts();
    if let Some(trace) = &trace {
        trace.response_started(parts.status.as_u16());
    }
    registry.diagnostics.record(
        Some(&request_id),
        crate::cursor::diagnostics::Observation::Upstream {
            status: parts.status.as_u16(),
        },
    );
    let mut stats = super::run::response::Stats::start(
        crate::cursor::transport::inference_flow(&request_id),
        std::time::Instant::now(),
    );
    let guard = UpstreamRunGuard {
        registry,
        request_id,
        generation,
    };
    let trace = TraceStreamSink::new(trace, "cursor_official");
    let stream = async_stream::stream! {
        let _guard=guard;
        let mut trace=trace;
        let mut body = body.into_data_stream();
        while let Some(chunk) = body.next().await {
            match chunk {
                Ok(chunk) => {
                    stats.observe(&chunk);
                    trace.chunk(&chunk);
                    yield Ok::<Bytes, axum::Error>(chunk);
                }
                Err(error) => {
                    _guard.registry.diagnostics.stage(&_guard.request_id, "upstream_interrupted");
                    trace.finish(Some(error.to_string()));
                    yield Err(error);
                    return;
                }
            }
        }
        _guard.registry.diagnostics.stage(&_guard.request_id, stats.stage());
        trace.finish(None);
    };
    Response::from_parts(parts, Body::from_stream(stream))
}

// Local output consists of one complete uncompressed Connect frame per chunk.
// Keep the live client bytes intact, but never persist generated PNGs in traces.
fn contains_image_payload(frame: &[u8]) -> bool {
    use crate::cursor::protocol::proto::agent::v1 as pb;
    use prost::Message;
    if frame.first() != Some(&0) {
        return false;
    }
    let Some(body) = frame.get(5..) else {
        return true;
    };
    let Ok(message) = pb::AgentServerMessage::decode(body) else {
        return true;
    };
    match message.message {
        Some(pb::agent_server_message::Message::ExecServerMessage(exec)) => {
            matches!(exec.message,Some(pb::exec_server_message::Message::WriteArgs(write)) if !write.file_bytes.is_empty())
        }
        Some(pb::agent_server_message::Message::InteractionUpdate(update)) => {
            let Some(pb::interaction_update::Message::ToolCallCompleted(event)) = update.message
            else {
                return false;
            };
            matches!(
                event.tool_call.and_then(|call| call.tool),
                Some(pb::tool_call::Tool::GenerateImageToolCall(_))
            )
        }
        _ => false,
    }
}

enum TraceStreamEvent {
    Chunk(Bytes),
    Finish(Option<String>),
}

/// How many response chunks may wait for the trace writer.
///
/// Tracing is an observation, so a slow trace writer must never stall the
/// response or grow memory without limit: at this bound the sink drops chunks
/// and records that the trace is truncated. `CursorTraceRecorder` applies the
/// same policy to its own queue.
const TRACE_STREAM_CAPACITY: usize = 256;

pub(super) struct TraceStreamSink {
    sender: Option<mpsc::Sender<TraceStreamEvent>>,
}

impl TraceStreamSink {
    pub(super) fn new(trace: Option<CursorTraceRecorder>, source: &'static str) -> Self {
        let Some(trace) = trace else {
            return Self { sender: None };
        };
        let (sender, mut receiver) = mpsc::channel(TRACE_STREAM_CAPACITY);
        tokio::spawn(async move {
            while let Some(event) = receiver.recv().await {
                match event {
                    TraceStreamEvent::Chunk(chunk) => {
                        if trace.is_disabled() {
                            continue;
                        }
                        if source == "byok_server" && contains_image_payload(&chunk) {
                            continue;
                        }
                        trace.response_chunk(source, chunk);
                    }
                    TraceStreamEvent::Finish(error) => {
                        trace.finish(error.as_deref());
                        return;
                    }
                }
            }
            trace.finish(None);
        });
        Self {
            sender: Some(sender),
        }
    }

    pub(super) fn chunk(&self, chunk: &Bytes) {
        if let Some(sender) = &self.sender {
            if sender.capacity() <= 1
                || sender
                    .try_send(TraceStreamEvent::Chunk(chunk.clone()))
                    .is_err()
            {
                tracing::warn!("dropping Cursor trace chunk: trace writer is behind");
            }
        }
    }

    pub(super) fn finish(&mut self, error: Option<String>) {
        if let Some(sender) = self.sender.take() {
            // A full queue only loses the error text: dropping the sender then
            // closes the channel, so the writer still calls `finish(None)`.
            if sender.try_send(TraceStreamEvent::Finish(error)).is_err() {
                tracing::warn!("dropping Cursor trace finish: trace writer is behind");
            }
        }
    }
}

impl Drop for TraceStreamSink {
    fn drop(&mut self) {
        if self.sender.is_some() {
            self.finish(Some(
                "response stream dropped before completion".to_string(),
            ));
        }
    }
}

struct UpstreamRunGuard {
    registry: TransportRegistry,
    request_id: String,
    generation: u64,
}

impl Drop for UpstreamRunGuard {
    fn drop(&mut self) {
        self.registry
            .finish_upstream(self.request_id.clone(), self.generation);
    }
}

#[cfg(test)]
mod image_trace_tests {
    use super::*;
    use crate::cursor::protocol::proto::agent::v1 as pb;
    use pb::agent_server_message::Message;

    fn filtered(message: Message) -> bool {
        let frame = connect::encode_message(&pb::AgentServerMessage {
            message: Some(message),
            ..Default::default()
        })
        .unwrap();
        contains_image_payload(&frame)
    }

    #[test]
    fn filters_binary_writes_and_image_previews_but_preserves_text_events() {
        let write = |file_bytes| {
            Message::ExecServerMessage(pb::ExecServerMessage {
                message: Some(pb::exec_server_message::Message::WriteArgs(pb::WriteArgs {
                    file_bytes,
                    ..Default::default()
                })),
                ..Default::default()
            })
        };
        assert!(filtered(write(vec![137, 80, 78, 71])));
        assert!(!filtered(write(Vec::new())));
        let completed = |tool| {
            Message::InteractionUpdate(pb::InteractionUpdate {
                message: Some(pb::interaction_update::Message::ToolCallCompleted(
                    pb::ToolCallCompletedUpdate {
                        tool_call: Some(pb::ToolCall {
                            tool: Some(tool),
                            ..Default::default()
                        }),
                        ..Default::default()
                    },
                )),
                ..Default::default()
            })
        };
        assert!(filtered(completed(
            pb::tool_call::Tool::GenerateImageToolCall(Default::default())
        )));
        assert!(!filtered(completed(pb::tool_call::Tool::ReadToolCall(
            Default::default()
        ))));
    }
}
