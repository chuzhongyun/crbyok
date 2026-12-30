//! Records Cursor request traces without blocking request or runtime paths.

mod event;
mod worker;

use std::sync::{
    atomic::{AtomicBool, AtomicU8, Ordering},
    Arc,
};

use bytes::Bytes;
use tokio::sync::mpsc;

use crate::storage::{BlobId, Store};

use event::{TraceEvent, TRACE_DISABLED, TRACE_UNKNOWN};

const TRACE_QUEUE_CAPACITY: usize = 512;

// Reserve one FIFO slot for each admitted trace's terminal event. Recorders
// for the same request may be created independently by RunSSE and BidiAppend.
type Terminals =
    Arc<parking_lot::Mutex<std::collections::HashMap<String, mpsc::OwnedPermit<TraceEvent>>>>;

#[derive(Clone)]
pub struct CursorTraceService {
    sender: mpsc::Sender<TraceEvent>,
    terminals: Terminals,
}

impl CursorTraceService {
    /// Spawns the writer under `tasks`, so a slow disk delays a Run through the
    /// bounded queue instead of leaving an unsupervised task behind at shutdown.
    pub fn new(store: Store, tasks: &crate::tasks::TaskGroup) -> Self {
        let (sender, receiver) = mpsc::channel(TRACE_QUEUE_CAPACITY);
        tasks.spawn(
            "transport.trace_writer",
            worker::run(store, receiver, tasks.cancellation()),
        );
        Self {
            sender,
            terminals: Default::default(),
        }
    }

    pub fn recorder(&self, request_id: &str) -> CursorTraceRecorder {
        CursorTraceRecorder {
            request_id: Arc::from(request_id),
            sender: self.sender.clone(),
            terminals: self.terminals.clone(),
            finished: Arc::new(AtomicBool::new(false)),
            activation: Arc::new(AtomicU8::new(TRACE_UNKNOWN)),
        }
    }
}

#[derive(Clone)]
pub struct CursorTraceRecorder {
    request_id: Arc<str>,
    sender: mpsc::Sender<TraceEvent>,
    terminals: Terminals,
    finished: Arc<AtomicBool>,
    activation: Arc<AtomicU8>,
}

impl CursorTraceRecorder {
    pub fn request_id(&self) -> &str {
        &self.request_id
    }

    pub(crate) fn is_disabled(&self) -> bool {
        self.activation.load(Ordering::Acquire) == TRACE_DISABLED
    }

    pub fn begin(
        &self,
        conversation_id: Option<&str>,
        route: &str,
        model_id: Option<&str>,
        http_version: Option<&'static str>,
    ) {
        let mut slots = self.terminals.lock();
        if slots.contains_key(self.request_id.as_ref()) {
            // Another action on the same stream must not displace its terminal permit.
            self.resume();
            return;
        }
        let Ok(permit) = self.sender.clone().try_reserve_owned() else {
            self.activation.store(TRACE_DISABLED, Ordering::Release);
            return;
        };
        slots.insert(self.request_id.to_string(), permit);
        if self
            .sender
            .try_send(TraceEvent::Begin {
                request_id: self.request_id.to_string(),
                activation: self.activation.clone(),
                conversation_id: conversation_id.map(str::to_owned),
                route: route.to_owned(),
                model_id: model_id.map(str::to_owned),
                http_version,
            })
            .is_err()
        {
            slots.remove(self.request_id.as_ref());
            self.activation.store(TRACE_DISABLED, Ordering::Release);
            tracing::warn!("Cursor trace admission queue full");
        }
    }

    pub fn resume(&self) {
        self.send_control(TraceEvent::Resume {
            request_id: self.request_id.to_string(),
            activation: self.activation.clone(),
        });
    }

    pub fn request(&self, artifact_type: &str, data: Bytes, metadata: serde_json::Value) {
        self.send(TraceEvent::Request {
            request_id: self.request_id.to_string(),
            artifact_type: artifact_type.to_owned(),
            data,
            metadata,
        });
    }

    pub fn artifact(
        &self,
        artifact_type: &str,
        source: &str,
        data: &[u8],
        metadata: serde_json::Value,
    ) {
        self.send(TraceEvent::Artifact {
            request_id: self.request_id.to_string(),
            artifact_type: artifact_type.to_owned(),
            source: source.to_owned(),
            data: Bytes::copy_from_slice(data),
            metadata,
        });
    }

    pub fn linked_blob(
        &self,
        artifact_type: &str,
        source: &str,
        blob_id: &BlobId,
        metadata: serde_json::Value,
    ) {
        self.send(TraceEvent::LinkedBlob {
            request_id: self.request_id.to_string(),
            artifact_type: artifact_type.to_owned(),
            source: source.to_owned(),
            blob_id: blob_id.clone(),
            metadata,
        });
    }

    pub fn response_started(&self, status: u16) {
        self.send(TraceEvent::ResponseStarted {
            request_id: self.request_id.to_string(),
            status,
        });
    }

    pub fn response_chunk(&self, source: &str, data: Bytes) {
        if self.finished.load(Ordering::Acquire) {
            return;
        }
        self.send(TraceEvent::ResponseChunk {
            request_id: self.request_id.to_string(),
            source: source.to_owned(),
            data,
        });
    }

    pub fn finish(&self, error: Option<&str>) {
        if self.finished.swap(true, Ordering::AcqRel) {
            return;
        }
        let event = TraceEvent::Finish {
            request_id: self.request_id.to_string(),
            error: error.map(str::to_owned),
        };
        if let Some(slot) = self.terminals.lock().remove(self.request_id.as_ref()) {
            slot.send(event);
        } else {
            self.send_control(event);
        }
    }

    fn send(&self, event: TraceEvent) {
        if self.activation.load(Ordering::Acquire) == TRACE_DISABLED {
            return;
        }
        if self.sender.capacity() <= 32 {
            static DROPPED: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
            let dropped = DROPPED.fetch_add(1, Ordering::Relaxed) + 1;
            if dropped.is_power_of_two() {
                tracing::warn!(dropped, "Cursor trace content queue saturated");
            }
            return;
        }
        self.send_control(event);
    }

    fn send_control(&self, event: TraceEvent) {
        if let Err(error) = self.sender.try_send(event) {
            tracing::warn!(
                request_id = %self.request_id,
                %error,
                "dropping Cursor trace event"
            );
        }
    }
}

#[cfg(test)]
impl CursorTraceRecorder {
    /// A recorder that never records, for tests that only need the handle.
    pub(crate) fn detached() -> Self {
        let (sender, _receiver) = mpsc::channel(1);
        Self {
            request_id: Arc::from("test"),
            sender,
            terminals: Default::default(),
            finished: Arc::new(AtomicBool::new(false)),
            activation: Arc::new(AtomicU8::new(TRACE_DISABLED)),
        }
    }
}
