//! Incremental Connect upload. An envelope owns its byte reservations until delivery.
use axum::body::BodyDataStream;
use bytes::{Bytes, BytesMut};
use futures_util::StreamExt;
use prost::Message;
use std::{collections::VecDeque, io::Read, sync::Arc};
use tokio::sync::{OwnedSemaphorePermit, Semaphore};

use super::super::body::BIDI_APPEND_LIMIT as LIMIT;
use super::{bidi, connect, pb, Error, Result, TransportRegistry};
use pb::agent_client_message::Message as Kind;

pub(super) struct Envelope {
    pub raw: Bytes,
    pub decoded: bidi::DecodedAppend,
    _permits: Vec<OwnedSemaphorePermit>,
}

pub(super) struct Input {
    stream: BodyDataStream,
    tail: Bytes,
    budget: Arc<Semaphore>,
    gzip: bool,
    id: String,
    pub flow: u64,
    pub started: std::time::Instant,
    closed: bool,
    seq: i64,
    pending: VecDeque<Envelope>,
}

impl Input {
    pub fn new(stream: BodyDataStream, budget: Arc<Semaphore>, gzip: bool, id: String) -> Self {
        Self {
            stream,
            budget,
            gzip,
            flow: crate::cursor::transport::inference_flow(&id),
            started: std::time::Instant::now(),
            closed: false,
            id,
            seq: 0,
            tail: Bytes::new(),
            pending: VecDeque::new(),
        }
    }

    async fn fill(&mut self, buf: &mut BytesMut, size: usize) -> Result<bool> {
        while buf.len() < size {
            if self.tail.is_empty() {
                self.tail = match self.stream.next().await {
                    Some(Ok(bytes)) => bytes,
                    Some(Err(_)) => return Err(Error::Protocol("Run upload interrupted".into())),
                    None if buf.is_empty() => return Ok(false),
                    None => return Err(Error::Protocol("truncated Run envelope".into())),
                };
            }
            let n = (size - buf.len()).min(self.tail.len());
            buf.extend_from_slice(&self.tail.split_to(n));
        }
        Ok(true)
    }

    async fn read(&mut self) -> Result<Option<Envelope>> {
        let mut buf = BytesMut::with_capacity(5);
        if !self.fill(&mut buf, 5).await? {
            self.closed = true;
            return Ok(None);
        }
        let size = u32::from_be_bytes(buf[1..5].try_into().unwrap()) as usize;
        if size > LIMIT {
            return Err(Error::PayloadTooLarge(LIMIT));
        }
        if buf[0] > 1 || (buf[0] == 1 && !self.gzip) {
            return Err(Error::Protocol(
                "invalid Connect compression or flags".into(),
            ));
        }
        let mut permits = vec![reserve(&self.budget, size + 5)?];
        self.fill(&mut buf, 5 + size).await?;
        let raw = connect::take_client_frame(&mut buf, LIMIT)?
            .ok_or_else(|| Error::Protocol("missing Run frame".into()))?;
        let message = decode(&raw, &self.budget, &mut permits)?;
        let decoded = bidi::DecodedAppend {
            request_id: self.id.clone(),
            seqno: self.seq,
            message,
        };
        self.seq += 1;
        Ok(Some(Envelope {
            raw,
            decoded,
            _permits: permits,
        }))
    }

    pub async fn select(&mut self, registry: &TransportRegistry) -> Result<bool> {
        let mut bytes = 0;
        while self.pending.len() < 16 {
            let frame = self
                .read()
                .await
                .inspect_err(|error| {
                    if matches!(error, Error::Decode(_) | Error::Protocol(_)) {
                        registry.diagnostics.stage(&self.id, "run_decode");
                        registry.request_http1("run_decode");
                    }
                })?
                .ok_or_else(|| Error::Protocol("Run ended before model selection".into()))?;
            bytes += frame.raw.len();
            if bytes > LIMIT {
                return Err(Error::PayloadTooLarge(LIMIT));
            }
            let route = match &frame.decoded.message.message {
                Some(Kind::ClientHeartbeat(_) | Kind::PrewarmRequest(_)) => None,
                Some(Kind::RunRequest(_)) => Some(local(registry, &frame.decoded).await?),
                _ => {
                    return Err(Error::Protocol(
                        "Run requires a model before client actions".into(),
                    ))
                }
            };
            self.pending.push_back(frame);
            if let Some(selected) = route {
                return Ok(selected);
            }
        }
        Err(Error::Protocol("too many Run preamble frames".into()))
    }

    pub fn first(&self) -> &bidi::DecodedAppend {
        &self.pending.back().expect("selected Run").decoded
    }

    pub async fn next(
        &mut self,
        registry: &TransportRegistry,
        is_local: bool,
    ) -> Result<Option<Envelope>> {
        if let Some(frame) = self.pending.pop_front() {
            return Ok(Some(frame));
        }
        let Some(frame) = self.read().await? else {
            return Ok(None);
        };
        match &frame.decoded.message.message {
            Some(Kind::RunRequest(_)) if local(registry, &frame.decoded).await? != is_local => {
                return Err(Error::Protocol(
                    "changing Run destination requires a new stream".into(),
                ))
            }
            None => return Err(Error::Protocol("unknown AgentClientMessage".into())),
            _ => {}
        }
        Ok(Some(frame))
    }
}

async fn local(registry: &TransportRegistry, req: &bidi::DecodedAppend) -> Result<bool> {
    let id = req.model_id().ok_or_else(|| {
        registry.diagnostics.stage(&req.request_id, "missing_model");
        Error::Protocol("missing Run model".into())
    })?;
    if bidi::local_model(registry, id)
        .await
        .inspect_err(|_| registry.diagnostics.stage(&req.request_id, "lookup_failed"))?
    {
        return Ok(true);
    }
    if let Some(Kind::RunRequest(run)) = &req.message.message {
        if run
            .model_details
            .iter()
            .chain(run.selected_subagent_model_details.iter())
            .any(|m| m.credentials.is_some())
            || run
                .model_details
                .as_ref()
                .is_some_and(|m| !m.model_id.is_empty() && m.model_id != id)
        {
            registry
                .diagnostics
                .stage(&req.request_id, "ambiguous_model");
            return Err(Error::Protocol(
                "ambiguous Run model credentials or identity".into(),
            ));
        }
    }
    if !registry.official_model(id) {
        registry.diagnostics.stage(&req.request_id, "unknown_model");
        return Err(Error::Protocol(
            "unknown Run model, refresh Cursor model catalog".into(),
        ));
    }
    Ok(false)
}

impl Drop for Input {
    fn drop(&mut self) {
        tracing::info!(
            flow = self.flow,
            frames = self.seq,
            half_closed = self.closed,
            "Cursor Run upload stopped"
        );
    }
}

fn reserve(budget: &Arc<Semaphore>, len: usize) -> Result<OwnedSemaphorePermit> {
    budget
        .clone()
        .try_acquire_many_owned(len as u32)
        .map_err(|_| Error::PayloadTooLarge(LIMIT))
}

fn decode(
    raw: &Bytes,
    budget: &Arc<Semaphore>,
    permits: &mut Vec<OwnedSemaphorePermit>,
) -> Result<pb::AgentClientMessage> {
    if raw[0] == 0 {
        permits.push(reserve(budget, raw.len())?);
        return Ok(pb::AgentClientMessage::decode(&raw[5..])?);
    }
    let mut reader = flate2::read::MultiGzDecoder::new(&raw[5..]);
    let mut data = Vec::new();
    let mut block = [0; 16384];
    loop {
        let len = reader
            .read(&mut block)
            .map_err(|_| Error::Protocol("invalid gzip Run frame".into()))?;
        if len == 0 {
            break;
        }
        if data.len() + len > LIMIT {
            return Err(Error::PayloadTooLarge(LIMIT));
        }
        permits.push(reserve(budget, len * 2)?);
        data.extend_from_slice(&block[..len]);
    }
    Ok(pb::AgentClientMessage::decode(data.as_slice())?)
}
