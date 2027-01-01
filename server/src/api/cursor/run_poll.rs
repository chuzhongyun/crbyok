//! Cursor's polling transport. BidiAppend owns selection and execution. One
//! reader per request survives individual HTTP responses, including empty polls.
use super::{
    body,
    proxy::{self, CursorProxy},
    run_sse,
};
use crate::{
    cursor::{
        protocol::{connect, proto::agent::v1 as pb},
        transport::{TransportRegistry, TransportRoute},
    },
    Error, Result,
};
use axum::{
    body::{Body, Bytes},
    extract::{Extension, State},
    http::{Request, Response},
};
use bytes::BytesMut;
use futures_util::{Stream, StreamExt};
use prost::Message;
use std::{collections::HashMap, convert::Infallible, sync::Arc, time::Duration};
use tokio::sync::{mpsc, oneshot};

const POLL_WAIT: Duration = Duration::from_secs(10);
const IDLE: Duration = Duration::from_secs(60);

struct Poll {
    request: Request<Body>,
    reply: oneshot::Sender<Result<Response<Body>>>,
}

#[derive(Default, Clone)]
pub(super) struct Polls(Arc<parking_lot::Mutex<HashMap<String, mpsc::Sender<Poll>>>>);

pub(super) async fn handler(
    State(registry): State<TransportRegistry>,
    Extension(proxy): Extension<CursorProxy>,
    Extension(polls): Extension<Polls>,
    request: Request<Body>,
) -> Result<Response<Body>> {
    let (parts, body) = request.into_parts();
    let bytes = body::read(body, body::RUN_SSE_LIMIT).await?;
    let request: pb::BidiPollRequest = connect::decode_unary(&bytes).inspect_err(|_| {
        registry.diagnostics.record(
            None,
            crate::cursor::diagnostics::Observation::Stage {
                stage: "poll_decode",
            },
        )
    })?;
    let id = request
        .request_id
        .map(|r| r.request_id)
        .filter(|s| !s.is_empty())
        .ok_or_else(|| Error::Protocol("RunPoll requires request_id".into()))?;

    let existing = polls.0.lock().get(&id).cloned();
    let sender = if let Some(sender) = existing {
        sender
    } else {
        registry.diagnostics.inference_event("poll", &id);
        if request.start_request != Some(true) {
            registry.diagnostics.stage(&id, "route_failed");
            return Err(Error::RunNotFound(id));
        }
        let route = registry.wait_route(&id).await;
        let mut sessions = polls.0.lock();
        sessions
            .entry(id.clone())
            .or_insert_with(|| {
                let (tx, rx) = mpsc::channel(1);
                let active = tx.clone();
                let polls = Arc::downgrade(&polls.0);
                let id = id.clone();
                let owner = registry.clone();
                let stop = registry.tasks().cancellation();
                registry.tasks().spawn("cursor.poll", async move {
                    tokio::select! {
                        _ = stop.cancelled() => {},
                        _ = serve(&owner, &id, &route, proxy, rx) => {},
                    }
                    if let TransportRoute::Upstream(generation) = route {
                        owner.finish_upstream(id.clone(), generation);
                    }
                    if let Some(polls) = polls.upgrade() {
                        let mut sessions = polls.lock();
                        if sessions.get(&id).is_some_and(|s| s.same_channel(&active)) {
                            sessions.remove(&id);
                        }
                    }
                });
                tx
            })
            .clone()
    };
    let (reply, result) = oneshot::channel();
    sender
        .try_send(Poll {
            request: Request::from_parts(parts, Body::from(bytes)),
            reply,
        })
        .map_err(|_| Error::Protocol("RunPoll already pending or closed".into()))?;
    result.await.map_err(|_| Error::RunNotFound(id))?
}

async fn serve(
    registry: &TransportRegistry,
    id: &str,
    route: &TransportRoute,
    proxy: CursorProxy,
    mut rx: mpsc::Receiver<Poll>,
) {
    let mut local = None;
    let mut seqno = 0;
    while let Ok(Some(Poll { request, mut reply })) = tokio::time::timeout(IDLE, rx.recv()).await {
        let result = tokio::select! {
            _ = reply.closed() => break,
            result = async {
                match route {
                    TransportRoute::Failed(message) => Err(Error::Protocol(message.clone())),
                    TransportRoute::Upstream(_) => {
                        let response = proxy::forward_buffered(&proxy, request).await
                            .inspect_err(|_| registry.diagnostics.stage(id, "upstream_failed"))?;
                        let done = if !response.status.is_success() {
                            registry.diagnostics.record(Some(id), crate::cursor::diagnostics::Observation::Upstream {
                                status: response.status.as_u16(),
                            });
                            true
                        } else if let Some(stage) = upstream_terminal(&response.body)? {
                            registry.diagnostics.stage(id, stage);
                            true
                        } else {
                            false
                        };
                        Ok((response.into_response(), done))
                    }
                    TransportRoute::Local => {
                        if local.is_none() {
                            let handle = registry.local(id).await.ok_or_else(|| Error::RunNotFound(id.into()))?;
                            let trace = handle.trace().cloned();
                            if let Some(trace) = &trace { trace.response_started(200); }
                            local = Some(Box::pin(run_sse::local_body_stream(
                                handle.subscribe_live(), handle, trace,
                            )));
                        }
                        slice(local.as_mut().unwrap(), &mut seqno).await
                    }
                }
            } => result,
        };
        if result.is_err() {
            registry.diagnostics.stage(id, "route_failed");
        }
        let done = !matches!(result, Ok((_, false)));
        if reply.send(result.map(|(response, _)| response)).is_err() || done {
            break;
        }
    }
}

fn upstream_terminal(bytes: &[u8]) -> Result<Option<&'static str>> {
    for (flags, payload) in connect::decode_frames(bytes)? {
        if flags & connect::END_STREAM_FLAG != 0 {
            return Ok(serde_json::from_slice::<serde_json::Value>(&payload)?
                .get("error")
                .map(|_| super::run::response::terminal_stage(&payload)));
        }
        if pb::BidiPollResponse::decode(payload)?.eof == Some(true) {
            return Ok(Some("upstream_end"));
        }
    }
    Ok(None)
}

async fn slice(
    input: &mut (impl Stream<Item = std::result::Result<Bytes, Infallible>> + Unpin),
    seqno: &mut i64,
) -> Result<(Response<Body>, bool)> {
    let mut out = BytesMut::new();
    let mut done = false;
    let mut end = connect::encode_end_stream();
    // Each local output chunk is exactly one uncompressed Connect envelope.
    // Only the inner protobuf belongs in BidiPollResponse.data.
    while out.len() < 512 * 1024 {
        let wait = if out.is_empty() {
            POLL_WAIT
        } else {
            Duration::ZERO
        };
        let Ok(frame) = tokio::time::timeout(wait, input.next()).await else {
            break;
        };
        let Some(Ok(frame)) = frame else {
            return Err(Error::Protocol(
                "RunPoll ended without terminal frame".into(),
            ));
        };
        done = run_sse::is_end_stream_frame(&frame);
        let data = if done {
            end = frame;
            if run_sse::end_stream_error(&end).is_some() {
                break;
            }
            String::new()
        } else {
            let payload = frame
                .get(5..)
                .ok_or_else(|| Error::Protocol("short RunPoll frame".into()))?;
            hex::encode(payload)
        };
        let packet = pb::BidiPollResponse {
            seqno: *seqno,
            data,
            eof: done.then_some(true),
        };
        out.extend_from_slice(&connect::encode_message(&packet)?);
        *seqno += 1;
        if done {
            break;
        }
    }
    out.extend_from_slice(&end);
    let response = Response::builder()
        .header("content-type", "application/connect+proto")
        .header("connect-protocol-version", "1")
        .header("cache-control", "no-store")
        .body(Body::from(out.freeze()))
        .expect("static poll headers");
    Ok((response, done))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[tokio::test]
    async fn poll_preserves_connect_error_instead_of_clean_eof() {
        let error = connect::encode_error_end_stream(&connect::ConnectStreamError {
            code: connect::ConnectCode::Unavailable,
            message: "busy".into(),
            details: vec![],
        })
        .unwrap();
        let mut input = futures_util::stream::iter([Ok(error.clone())]);
        let (response, done) = slice(&mut input, &mut 0).await.unwrap();
        assert!(done);
        let bytes = axum::body::to_bytes(response.into_body(), 1024)
            .await
            .unwrap();
        assert_eq!(bytes, error);
        assert_eq!(
            upstream_terminal(&bytes).unwrap(),
            Some("upstream_unavailable")
        );
        assert!(upstream_terminal(&connect::encode_end_stream())
            .unwrap()
            .is_none());
    }
}
