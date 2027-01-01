//! Bidirectional Connect Run. The proxy owns the RPC, the conversation actor owns turns.
mod input;
pub(super) mod response;
#[cfg(test)]
mod tests;

use super::{bidi, handlers, proxy, run_sse};
use crate::{
    cursor::{
        protocol::{
            connect::{self, ConnectCode},
            proto::agent::v1 as pb,
        },
        TransportCommand, TransportRegistry,
    },
    tasks::TaskGroup,
    Error, Result,
};
use axum::http::{header, HeaderMap, Request, Response, StatusCode, Version};
use bytes::Bytes;
use futures_util::StreamExt;
use hudsucker::Body;
use input::Input;
use std::{sync::Arc, time::Duration};
use tokio::sync::{mpsc, Semaphore};

const MEDIA: &str = "application/connect+proto";
const WAIT: Duration = Duration::from_secs(30);

#[derive(Clone)]
pub(crate) struct AgentRun {
    registry: TransportRegistry,
    tasks: TaskGroup,
    budget: Arc<Semaphore>,
}

impl AgentRun {
    pub fn new(registry: TransportRegistry, tasks: TaskGroup) -> Self {
        Self {
            registry,
            tasks,
            budget: Arc::new(Semaphore::new(256 * 1024 * 1024)),
        }
    }

    pub(crate) fn observe_proxy(
        &self,
        id: Option<&str>,
        rpc: &'static str,
        http: &'static str,
        dispatch: &'static str,
    ) {
        self.registry.diagnostics.record(
            id,
            crate::cursor::diagnostics::Observation::Proxy {
                rpc,
                http,
                dispatch,
            },
        );
    }

    pub(crate) fn request_http1(&self, reason: &'static str) {
        self.registry.request_http1(reason);
    }

    pub(crate) fn observe_http(&self, version: &'static str) {
        self.registry.observe_agent_http(Some(version));
    }

    pub async fn handle(&self, request: Request<Body>) -> Response<Body> {
        let (parts, body) = request.into_parts();
        let http_version = proxy::client_http_version(parts.version);
        if let Some(version) = http_version {
            self.observe_http(version);
        }
        let id = format!("h2-{}", uuid::Uuid::new_v4());
        self.observe_proxy(Some(&id), "Run", "2", "direct");
        let flow = crate::cursor::transport::inference_flow(&id);
        tracing::info!(
            rpc = %"Run",
            http = %"2",
            dispatch = %"direct",
            flow,
            "Cursor inference proxy"
        );
        let headers = &parts.headers;
        let value = |key: &str| {
            headers
                .get(key)
                .map(|v| v.to_str().unwrap_or("invalid").trim().to_ascii_lowercase())
        };
        if value("content-type")
            .as_deref()
            .and_then(|s| s.split(';').next())
            .map(str::trim)
            != Some(MEDIA)
            || value("content-encoding").is_some_and(|v| v != "identity")
            || value("connect-protocol-version").is_some_and(|v| v != "1")
            || value("connect-content-encoding").is_some_and(|v| v != "identity" && v != "gzip")
        {
            self.registry.diagnostics.stage(&id, "run_rejected");
            self.request_http1("unsupported_run_encoding");
            let mut res = Response::new(Body::empty());
            *res.status_mut() = StatusCode::UNSUPPORTED_MEDIA_TYPE;
            return res;
        }
        let Some(slot) = self.registry.try_run_slot() else {
            self.registry.diagnostics.stage(&id, "capacity");
            return failure(Error::PayloadTooLarge(0));
        };
        let mut input = Input::new(
            axum::body::Body::new(body).into_data_stream(),
            self.budget.clone(),
            value("connect-content-encoding").as_deref() == Some("gzip"),
            id.clone(),
        );
        let stop = self.tasks.cancellation();
        let local = tokio::select! {
            _ = stop.cancelled() => return failure(Error::Cancelled),
            outcome = tokio::time::timeout(WAIT, input.select(&self.registry)) => match outcome {
                Ok(Ok(local)) => local,
                Ok(Err(err)) => return failure(err),
                Err(_) => {
                    self.registry.diagnostics.stage(&id, "run_timeout");
                    self.request_http1("run_handshake_timeout");
                    return failure(Error::Protocol("Run selection timed out".into()));
                }
            }
        };
        self.registry
            .diagnostics
            .inference_event(if local { "h2_byok" } else { "h2_official" }, &id);
        let mut response = if local {
            let parent = match handlers::parent_headers(headers) {
                Ok(p) => p,
                Err(e) => {
                    self.registry.diagnostics.stage(&id, "invalid_parent");
                    return failure(e);
                }
            };
            let handle = match self.registry.get_or_create(&id).await {
                Ok(h) => h,
                Err(e) => {
                    self.registry.diagnostics.stage(&id, "append_failed");
                    return failure(e);
                }
            };
            let trace = self.registry.trace(&id);
            trace.begin(
                input.first().conversation_id(),
                "local_byok",
                input.first().model_id(),
                http_version,
            );
            trace.response_started(200);
            let mut trace = run_sse::TraceStreamSink::new(Some(trace), "byok_server");
            let registry = self.registry.clone();
            let mut rx = handle.subscribe_live();
            let mut stats = response::Stats::new(&input);
            let (tx, body) = output(slot);
            self.tasks.spawn("run.local", async move {
                let upload = async {
                    while let Some(frame) = input.next(&registry, true).await? {
                        bidi::deliver(&handle, frame.decoded, parent.clone(), http_version).await?;
                    }
                    handle.command(TransportCommand::InputClosed).await?;
                    // A half-closed client cannot supply a missing tool or KV response.
                    // Give the actor time to commit and flush an already complete turn.
                    tokio::time::sleep(WAIT).await;
                    Err::<(), Error>(Error::Protocol(
                        "Run input ended with outstanding work".into(),
                    ))
                };
                let download = async {
                    while let Some(frame) = rx.recv().await {
                        let last = run_sse::is_end_stream_frame(&frame);
                        stats.observe(&frame);
                        trace.chunk(&frame);
                        if last {
                            trace.finish(run_sse::end_stream_error(&frame));
                        }
                        tx.send(frame).await.map_err(|_| Error::Cancelled)?;
                        if last {
                            return Ok(());
                        }
                    }
                    Err(Error::PayloadTooLarge(0))
                };
                let outcome = tokio::select! {
                    _=stop.cancelled()=>Err(Error::Cancelled),
                    _=tx.closed()=>Err(Error::Cancelled),
                    result=upload=>result,
                    result=download=>result,
                };
                if let Err(err) = outcome {
                    let reason = match err {
                        Error::Cancelled => "cancelled",
                        Error::PayloadTooLarge(_) => "capacity",
                        _ => "interrupted",
                    };
                    registry.diagnostics.stage(
                        &id,
                        if matches!(err, Error::Cancelled) {
                            "cancelled"
                        } else {
                            "local_interrupted"
                        },
                    );
                    tracing::info!(flow, reason, "Cursor local Run aborted");
                    handle.mark_disconnected();
                    handle.disconnect().await;
                    if !matches!(err, Error::Cancelled) {
                        trace.finish(Some("Run interrupted".into()));
                        let _ = tokio::time::timeout(WAIT, tx.send(error_frame(err))).await;
                    }
                }
            });
            Response::new(body)
        } else {
            return tokio::select! {
                _ = stop.cancelled() => failure(Error::Cancelled),
                result = tokio::time::timeout(WAIT, self.official(parts, input, slot)) => match result {
                    Ok(Ok(response)) => response,
                    Ok(Err(e)) => {
                        self.registry.diagnostics.stage(&id, "upstream_failed");
                        failure(e)
                    }
                    Err(_) => {
                        self.registry.diagnostics.stage(&id, "upstream_unavailable");
                        failure(Error::Protocol("Cursor upstream handshake timed out".into()))
                    }
                }
            };
        };
        connect_headers(response.headers_mut());
        response
    }

    async fn official(
        &self,
        parts: axum::http::request::Parts,
        input: Input,
        slot: tokio::sync::OwnedSemaphorePermit,
    ) -> Result<Response<Body>> {
        let builder = crate::network::client_builder(self.registry.store()).await?;
        self.forward(builder, parts, input, slot).await
    }

    async fn forward(
        &self,
        builder: reqwest::ClientBuilder,
        parts: axum::http::request::Parts,
        mut input: Input,
        slot: tokio::sync::OwnedSemaphorePermit,
    ) -> Result<Response<Body>> {
        let client = builder
            .http2_prior_knowledge()
            .retry(reqwest::retry::never())
            .redirect(reqwest::redirect::Policy::none())
            .no_gzip()
            .no_deflate()
            .no_brotli()
            .no_zstd()
            .connect_timeout(WAIT)
            .build()?;
        let registry = self.registry.clone();
        let cancel = self.tasks.cancellation().child_token();
        let guard = cancel.clone().drop_guard();
        let flow = input.flow;
        let id = input.first().request_id.clone();
        let recorder = registry.diagnostics.clone();
        let mut stats = response::Stats::new(&input);
        let body = reqwest::Body::wrap_stream(async_stream::stream! {
            loop {
                let next=tokio::select! {
                    _=cancel.cancelled()=>break,
                    result=input.next(&registry,false)=>result,
                };
                match next {
                    Ok(Some(frame))=>yield Ok::<_,Error>(frame.raw),
                    Ok(None)=>break,
                    Err(err)=>{yield Err(err);break;},
                }
            }
        });
        let mut headers = parts.headers;
        clean_headers(&mut headers);
        let upstream = client
            .post(parts.uri.to_string())
            .headers(headers)
            .body(body)
            .send()
            .await?;
        if upstream.version() != Version::HTTP_2 {
            return Err(Error::Protocol("Cursor upstream requires HTTP/2".into()));
        }
        let status = upstream.status();
        recorder.record(
            Some(&id),
            crate::cursor::diagnostics::Observation::Upstream {
                status: status.as_u16(),
            },
        );
        tracing::info!(
            flow,
            upstream_http = "2",
            status = status.as_u16(),
            "Cursor official Run connected"
        );
        let (tx, downstream) = output(slot);
        let mut res = Response::new(downstream);
        *res.status_mut() = upstream.status();
        *res.headers_mut() = upstream.headers().clone();
        clean_headers(res.headers_mut());
        let stop = self.tasks.cancellation();
        self.tasks.spawn("run.official", async move {
            let _guard = guard;
            let mut stream = upstream.bytes_stream();
            let download = async {
                while let Some(chunk) = stream.next().await {
                    let Ok(chunk) = chunk else {
                        recorder.stage(&id, "upstream_interrupted");
                        tracing::warn!(flow, "Cursor official Run interrupted");
                        return;
                    };
                    if status == StatusCode::OK {
                        stats.observe(&chunk);
                    }
                    if tx.send(chunk).await.is_err() {
                        return;
                    }
                }
                if status == StatusCode::OK {
                    recorder.stage(&id, stats.stage());
                }
                if status == StatusCode::OK && !stats.complete() {
                    tracing::warn!(
                        flow,
                        "Cursor official Run ended without a complete Connect terminal frame"
                    );
                }
            };
            tokio::select! {
                _ = tx.closed() => {},
                _ = stop.cancelled() => {},
                _ = download => {}
            }
        });
        Ok(res)
    }
}

fn output(slot: tokio::sync::OwnedSemaphorePermit) -> (mpsc::Sender<Bytes>, Body) {
    let (tx, mut rx) = mpsc::channel::<Bytes>(2);
    let body = Body::from_stream(async_stream::stream! {
        let _slot=slot;
        while let Some(frame)=rx.recv().await {yield Ok::<_,hudsucker::Error>(frame);}
    });
    (tx, body)
}

fn clean_headers(headers: &mut HeaderMap) {
    proxy::remove_hop_by_hop_headers(headers);
    headers.remove(proxy::UPSTREAM_URL_HEADER);
    headers.remove(header::HOST);
    headers.remove(header::CONTENT_LENGTH);
}

fn connect_headers(headers: &mut HeaderMap) {
    headers.insert(header::CONTENT_TYPE, MEDIA.parse().unwrap());
    headers.insert("connect-protocol-version", "1".parse().unwrap());
}

fn error_frame(err: Error) -> Bytes {
    let (code, message) = match err {
        Error::Protocol(message) => (ConnectCode::InvalidArgument, message),
        Error::PayloadTooLarge(_) => (
            ConnectCode::ResourceExhausted,
            "Run capacity exceeded".into(),
        ),
        Error::Cancelled => (ConnectCode::Canceled, "Run cancelled".into()),
        Error::Decode(_) => (ConnectCode::InvalidArgument, "invalid Run protobuf".into()),
        _ => (ConnectCode::Unavailable, "Run transport unavailable".into()),
    };
    connect::encode_error_end_stream(&connect::ConnectStreamError {
        code,
        message,
        details: vec![],
    })
    .expect("serializable Connect error")
}
fn failure(error: Error) -> Response<Body> {
    let mut response = Response::new(Body::from(error_frame(error)));
    connect_headers(response.headers_mut());
    response
}
