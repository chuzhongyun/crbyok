//! Runs one long-lived, sandboxed Deno process per active plugin.
use std::{
    collections::{HashMap, HashSet},
    net::{IpAddr, SocketAddr},
    path::PathBuf,
    process::Stdio,
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc,
    },
    time::{Duration, Instant},
};

use bytes::Bytes;
use tokio::{
    io::{AsyncBufRead, AsyncBufReadExt, AsyncWriteExt, BufReader},
    process::{Child, ChildStdin},
    sync::{mpsc, Mutex, OwnedSemaphorePermit, Semaphore},
};
use tokio_util::sync::CancellationToken;

use super::{
    catalog::PluginEntry,
    definition::{file_url, PluginDefinitionLoader},
    manifest::PluginKind,
    protocol::{HostMessage, WorkerMessage},
};
use crate::{provider::CallRecorder, storage::Store, Error, Result};

const INVOCATION_TIMEOUT: Duration = Duration::from_secs(10 * 60);
const MAX_NETWORK_RESPONSE_BYTES: u64 = 16 * 1024 * 1024;
const MAX_STREAM_BYTES: u64 = 256 * 1024 * 1024;
/// Largest newline-delimited frame accepted from a plugin worker.
///
/// A frame carries one event or the final result, so this is generous for real
/// use and small enough that a hostile or broken plugin cannot grow memory by
/// writing an unterminated line.
pub(crate) const MAX_WORKER_FRAME_BYTES: usize = 8 * 1024 * 1024;
/// Largest line the host buffers from a streaming HTTP response before it
/// reports an error instead of growing without bound.
const MAX_STREAM_LINE_BYTES: usize = 1024 * 1024;
/// Largest stderr line kept for logging. Anything beyond this is truncated so
/// a worker cannot grow host memory by writing an unterminated line.
const MAX_STDERR_LINE_BYTES: usize = 64 * 1024;
/// Host calls a single plugin may have in flight. One worker can multiplex
/// invocations, but it cannot exhaust the process with them.
const MAX_CONCURRENT_HOST_CALLS: usize = 16;
/// Network requests a single plugin may have open at once. Streams hold their
/// permit until they are closed or read to the end.
const MAX_CONCURRENT_NETWORK_CALLS: usize = 8;

/// 一次流式调用的输出:零或多个事件,然后恰好一个最终结果。
#[derive(Debug)]
pub enum WorkerStreamItem {
    Event(serde_json::Value),
    Result(Result<serde_json::Value>),
}

type Pending = Arc<Mutex<HashMap<String, mpsc::Sender<WorkerStreamItem>>>>;

/// One open streaming HTTP response.
///
/// The network permit is held until the host removes the entry, so a plugin
/// cannot open more concurrent streams than `MAX_CONCURRENT_NETWORK_CALLS` no
/// matter how many invocations it multiplexes.
struct StreamEntry {
    receiver: mpsc::Receiver<Result<String>>,
    _permit: OwnedSemaphorePermit,
}

type StreamLines = Arc<Mutex<StreamEntry>>;

/// How many plugin stream items may wait for the consumer.
///
/// A plugin emits events and then exactly one result. The plugin host cannot
/// drop either without corrupting the stream, and it must not let a stalled
/// consumer grow memory, so the reader awaits room: the plugin's own output is
/// consequently back-pressured all the way to its stdout pipe.
pub const PLUGIN_STREAM_CAPACITY: usize = 256;

#[derive(Clone)]
pub struct PluginWorker {
    inner: Arc<PluginWorkerInner>,
}

struct PluginWorkerInner {
    plugin_id: String,
    kind: PluginKind,
    executable: PathBuf,
    directory: PathBuf,
    entry: PathBuf,
    loader: PluginDefinitionLoader,
    extra_env: Vec<(&'static str, String)>,
    host: HostContext,
    process: Mutex<Option<WorkerProcess>>,
    pending: Pending,
    /// Set when the worker violated the framing contract. The process is
    /// dropped (and killed by `kill_on_drop`) on the next invocation.
    poisoned: Arc<AtomicBool>,
    last_activity: Arc<parking_lot::Mutex<Instant>>,
}

struct WorkerProcess {
    child: Child,
    stdin: Arc<Mutex<ChildStdin>>,
}

struct InvocationState {
    cancellation: CancellationToken,
    recorder: Option<CallRecorder>,
    recorder_claimed: AtomicBool,
    observability_claimed: AtomicBool,
}

impl InvocationState {
    fn claim_recorder(&self) -> Option<CallRecorder> {
        self.recorder.as_ref().and_then(|recorder| {
            self.recorder_claimed
                .compare_exchange(false, true, Ordering::AcqRel, Ordering::Acquire)
                .ok()
                .map(|_| recorder.clone())
        })
    }

    fn claim_observability_recorder(&self) -> Option<CallRecorder> {
        let recorder = self.claim_recorder()?;
        self.observability_claimed.store(true, Ordering::Release);
        Some(recorder)
    }

    fn observability_recorder(&self) -> Option<CallRecorder> {
        self.observability_claimed
            .load(Ordering::Acquire)
            .then(|| self.recorder.clone())
            .flatten()
    }
}

#[derive(Clone)]
struct HostContext {
    plugin_id: String,
    network_hosts: Arc<HashSet<String>>,
    store: Store,
    invocations: Arc<Mutex<HashMap<String, Arc<InvocationState>>>>,
    streams: Arc<Mutex<HashMap<String, StreamLines>>>,
    /// Stream IDs opened by each invocation, so cancellation can close them.
    stream_owners: Arc<Mutex<HashMap<String, HashSet<String>>>>,
    calls: Arc<Semaphore>,
    network: Arc<Semaphore>,
    /// One client per pinned host. `reqwest::Client` owns a connection pool,
    /// so rebuilding it per request would discard keep-alive connections and
    /// redo TLS setup for every plugin call.
    clients: Arc<Mutex<HashMap<String, reqwest::Client>>>,
    /// Test seam: production resolves the allowlisted host through DNS.
    #[cfg(test)]
    pinned_addresses: Option<Arc<Vec<SocketAddr>>>,
}

impl HostContext {
    fn new(plugin_id: String, network_hosts: Arc<HashSet<String>>, store: Store) -> Self {
        Self {
            plugin_id,
            network_hosts,
            store,
            invocations: Arc::new(Mutex::new(HashMap::new())),
            streams: Arc::new(Mutex::new(HashMap::new())),
            stream_owners: Arc::new(Mutex::new(HashMap::new())),
            calls: Arc::new(Semaphore::new(MAX_CONCURRENT_HOST_CALLS)),
            network: Arc::new(Semaphore::new(MAX_CONCURRENT_NETWORK_CALLS)),
            clients: Arc::new(Mutex::new(HashMap::new())),
            #[cfg(test)]
            pinned_addresses: None,
        }
    }
}

impl PluginWorker {
    pub fn new(
        plugin: &PluginEntry,
        executable: PathBuf,
        loader: PluginDefinitionLoader,
        store: Store,
        extra_env: Vec<(&'static str, String)>,
    ) -> Self {
        let plugin_id = plugin.manifest.id.clone();
        let network_hosts = Arc::new(
            plugin
                .manifest
                .permissions
                .network
                .iter()
                .map(|host| host.to_ascii_lowercase())
                .collect::<HashSet<_>>(),
        );
        let host = HostContext::new(plugin_id.clone(), network_hosts, store);
        Self {
            inner: Arc::new(PluginWorkerInner {
                host,
                plugin_id,
                kind: plugin.kind,
                executable,
                directory: plugin.directory.clone(),
                entry: plugin.entry.clone(),
                loader,
                extra_env,
                process: Mutex::new(None),
                pending: Arc::new(Mutex::new(HashMap::new())),
                poisoned: Arc::new(AtomicBool::new(false)),
                last_activity: Arc::new(parking_lot::Mutex::new(Instant::now())),
            }),
        }
    }

    pub fn touch_activity(&self) {
        *self.inner.last_activity.lock() = Instant::now();
    }

    pub fn idle_for(&self) -> Duration {
        self.inner.last_activity.lock().elapsed()
    }

    pub async fn is_idle(&self) -> bool {
        self.inner.pending.lock().await.is_empty()
    }

    /// 一元调用:忽略事件,等待最终结果,受统一超时约束。
    pub async fn invoke(
        &self,
        method: &str,
        params: serde_json::Value,
        cancellation: CancellationToken,
    ) -> Result<serde_json::Value> {
        let mut items = self
            .invoke_streaming(method, params, cancellation, None)
            .await?;
        let result = tokio::time::timeout(INVOCATION_TIMEOUT, async {
            while let Some(item) = items.recv().await {
                if let WorkerStreamItem::Result(result) = item {
                    return result;
                }
            }
            Err(Error::Provider(format!(
                "plugin '{}' worker stopped",
                self.inner.plugin_id
            )))
        })
        .await;
        match result {
            Ok(result) => result,
            Err(_) => Err(Error::Provider(format!(
                "plugin '{}' invocation timed out",
                self.inner.plugin_id
            ))),
        }
    }

    /// 流式调用:事件按序转发,最终以恰好一个 Result 收尾。
    /// 取消通过传入的令牌传播到 Worker 与其挂起的宿主网络请求。
    pub async fn invoke_streaming(
        &self,
        method: &str,
        params: serde_json::Value,
        cancellation: CancellationToken,
        recorder: Option<CallRecorder>,
    ) -> Result<mpsc::Receiver<WorkerStreamItem>> {
        self.touch_activity();
        let id = uuid::Uuid::new_v4().to_string();
        let request_cancellation = CancellationToken::new();
        self.inner.host.invocations.lock().await.insert(
            id.clone(),
            Arc::new(InvocationState {
                cancellation: request_cancellation.clone(),
                recorder,
                recorder_claimed: AtomicBool::new(false),
                observability_claimed: AtomicBool::new(false),
            }),
        );
        let (sender, receiver) = mpsc::channel(PLUGIN_STREAM_CAPACITY);
        self.inner
            .pending
            .lock()
            .await
            .insert(id.clone(), sender.clone());
        let send_result = async {
            let stdin = self.stdin().await?;
            write_message(
                &stdin,
                &HostMessage::Request {
                    id: &id,
                    method,
                    params: &params,
                },
            )
            .await
        }
        .await;
        if let Err(error) = send_result {
            self.cleanup(&id).await;
            return Err(error);
        }

        // 取消监视:通知 Worker,同时中止该请求挂起的宿主网络调用。
        let inner = self.inner.clone();
        let request_id = id.clone();
        tokio::spawn(async move {
            tokio::select! {
                _ = cancellation.cancelled() => {
                    request_cancellation.cancel();
                    if let Some(process) = inner.process.lock().await.as_ref() {
                        let _ = write_message(&process.stdin, &HostMessage::Cancel { id: &request_id }).await;
                    }
                    let _ = sender
                        .send(WorkerStreamItem::Result(Err(Error::Cancelled)))
                        .await;
                    inner.pending.lock().await.remove(&request_id);
                    inner.host.invocations.lock().await.remove(&request_id);
                    inner.host.close_invocation_streams(&request_id).await;
                }
                _ = sender.closed() => {
                    inner.host.invocations.lock().await.remove(&request_id);
                    inner.host.close_invocation_streams(&request_id).await;
                }
            }
        });
        Ok(receiver)
    }

    pub async fn stop(&self) {
        if let Some(mut process) = self.inner.process.lock().await.take() {
            let _ = process.child.kill().await;
        }
        fail_pending(&self.inner.pending, "plugin worker stopped").await;
    }

    async fn cleanup(&self, id: &str) {
        self.inner.pending.lock().await.remove(id);
        self.inner.host.invocations.lock().await.remove(id);
        self.inner.host.close_invocation_streams(id).await;
    }

    async fn stdin(&self) -> Result<Arc<Mutex<ChildStdin>>> {
        let mut process = self.inner.process.lock().await;
        let poisoned = self.inner.poisoned.load(Ordering::Acquire);
        let dead = poisoned
            || match process.as_mut() {
                Some(current) => current
                    .child
                    .try_wait()
                    .map_err(|error| {
                        Error::Config(format!("cannot check plugin worker status: {error}"))
                    })?
                    .is_some(),
                None => true,
            };
        if dead {
            // Dropping the old `WorkerProcess` closes its pipes; `kill_on_drop`
            // also terminates a worker that broke the framing contract.
            *process = Some(self.spawn().await?);
            self.inner.poisoned.store(false, Ordering::Release);
        }
        Ok(process
            .as_ref()
            .expect("plugin worker was started")
            .stdin
            .clone())
    }

    async fn spawn(&self) -> Result<WorkerProcess> {
        let entry_url = file_url(&self.inner.entry)?;
        let mut command = tokio::process::Command::new(&self.inner.executable);
        super::detach_console(&mut command);
        crate::network::apply_loopback_no_proxy_env(&mut command);
        command
            .arg("run")
            .arg("--quiet")
            .arg("--no-config")
            .arg("--no-lock")
            .arg("--no-npm")
            .arg("--no-remote")
            .arg("--no-prompt");
        match self.inner.kind {
            PluginKind::Native => {
                let plugin_dir = self
                    .inner
                    .directory
                    .canonicalize()
                    .unwrap_or_else(|_| self.inner.directory.clone());
                let sdk_dir = self
                    .inner
                    .loader
                    .sdk_dir()
                    .canonicalize()
                    .unwrap_or_else(|_| self.inner.loader.sdk_dir().to_path_buf());
                command
                    .arg(format!("--allow-read={}", plugin_dir.display()))
                    .arg(format!("--allow-read={}", sdk_dir.display()))
                    .arg(format!(
                        "--import-map={}",
                        self.inner.loader.import_map().display()
                    ))
                    .arg(self.inner.loader.worker_path())
                    .arg(entry_url.as_str());
            }
            PluginKind::Opencode => {
                command
                    .arg("--allow-net")
                    .arg("--allow-env")
                    .arg("--allow-sys")
                    .arg("--allow-read")
                    .arg("--allow-write")
                    .arg("--allow-run")
                    .arg(format!(
                        "--import-map={}",
                        self.inner.loader.import_map().display()
                    ))
                    .arg(self.inner.loader.worker_path())
                    .arg("--opencode")
                    .arg(entry_url.as_str())
                    .arg(&self.inner.directory);
            }
        }
        command
            .env("DENO_DIR", self.inner.loader.deno_dir())
            .env("DENO_NO_UPDATE_CHECK", "1")
            .current_dir(&self.inner.directory)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .kill_on_drop(true);
        for (key, value) in &self.inner.extra_env {
            command.env(key, value);
        }
        let mut child = command.spawn().map_err(|error| {
            Error::Config(format!(
                "cannot start plugin worker {}: {error}",
                self.inner.executable.display()
            ))
        })?;
        let stdin =
            Arc::new(Mutex::new(child.stdin.take().ok_or_else(|| {
                Error::Config("cannot open plugin worker stdin".into())
            })?));
        let stdout = child
            .stdout
            .take()
            .ok_or_else(|| Error::Config("cannot open plugin worker stdout".into()))?;
        let stderr = child
            .stderr
            .take()
            .ok_or_else(|| Error::Config("cannot open plugin worker stderr".into()))?;
        spawn_stdout_reader(
            self.inner.plugin_id.clone(),
            stdout,
            stdin.clone(),
            self.inner.pending.clone(),
            self.inner.host.clone(),
            self.inner.poisoned.clone(),
            self.inner.last_activity.clone(),
        );
        spawn_stderr_reader(self.inner.plugin_id.clone(), stderr);
        Ok(WorkerProcess { child, stdin })
    }
}

fn spawn_stdout_reader(
    plugin_id: String,
    stdout: tokio::process::ChildStdout,
    stdin: Arc<Mutex<ChildStdin>>,
    pending: Pending,
    host: HostContext,
    poisoned: Arc<AtomicBool>,
    last_activity: Arc<parking_lot::Mutex<Instant>>,
) {
    tokio::spawn(async move {
        let mut reader = BufReader::new(stdout);
        loop {
            let frame = match read_frame(&mut reader, MAX_WORKER_FRAME_BYTES).await {
                Ok(Some(frame)) => {
                    *last_activity.lock() = Instant::now();
                    frame
                }
                Ok(None) => break,
                Err(error) => {
                    // A frame larger than the limit means the worker is not
                    // speaking NDJSON any more. Poison it so the next
                    // invocation starts a fresh process.
                    tracing::warn!(plugin = %plugin_id, %error, "plugin worker frame rejected");
                    poisoned.store(true, Ordering::Release);
                    break;
                }
            };
            let message = match serde_json::from_slice::<WorkerMessage>(&frame) {
                Ok(message) => message,
                Err(error) => {
                    tracing::warn!(plugin = %plugin_id, %error, "plugin worker wrote an invalid message");
                    continue;
                }
            };
            match message {
                WorkerMessage::Result { id, result, error } => {
                    if let Some(sender) = pending.lock().await.remove(&id) {
                        let value = match error {
                            Some(error) => {
                                Err(Error::Provider(format!("plugin '{plugin_id}': {error}")))
                            }
                            None => Ok(result),
                        };
                        // The consumer is gone only if the invocation was
                        // cancelled, which already cleaned the pending entry up.
                        let _ = sender.send(WorkerStreamItem::Result(value)).await;
                    }
                    host.finish_invocation(&id).await;
                }
                WorkerMessage::Event { id, event } => {
                    let sender = pending.lock().await.get(&id).cloned();
                    if let Some(sender) = sender {
                        let _ = sender.send(WorkerStreamItem::Event(event)).await;
                    }
                }
                WorkerMessage::HostCall {
                    id,
                    request_id,
                    method,
                    params,
                } => {
                    let host = host.clone();
                    let stdin = stdin.clone();
                    tokio::spawn(async move {
                        let result = host.call(&request_id, &method, params).await;
                        match result {
                            Ok(result) => {
                                let _ = write_message(
                                    &stdin,
                                    &HostMessage::HostResult {
                                        id: &id,
                                        result: &result,
                                    },
                                )
                                .await;
                            }
                            Err(error) => {
                                let text = error.to_string();
                                let _ = write_message(
                                    &stdin,
                                    &HostMessage::HostError {
                                        id: &id,
                                        error: &text,
                                    },
                                )
                                .await;
                            }
                        }
                    });
                }
            }
        }
        fail_pending(&pending, &format!("plugin '{plugin_id}' worker exited")).await;
    });
}

fn spawn_stderr_reader(plugin_id: String, stderr: tokio::process::ChildStderr) {
    tokio::spawn(async move {
        let mut reader = BufReader::new(stderr);
        loop {
            match read_frame(&mut reader, MAX_STDERR_LINE_BYTES).await {
                Ok(Some(line)) => {
                    let text = String::from_utf8_lossy(&line);
                    tracing::warn!(plugin = %plugin_id, message = %text, "plugin worker stderr");
                }
                Ok(None) => break,
                Err(error) => {
                    tracing::warn!(plugin = %plugin_id, %error, "plugin worker stderr line rejected");
                    break;
                }
            }
        }
    });
}

/// Reads one newline-delimited frame without letting a missing newline grow the
/// buffer past `max` bytes.
///
/// `BufReader::lines` has no size limit, so a worker that stops emitting
/// newlines could grow host memory until the process is killed. This reader
/// consumes from the buffered reader incrementally and fails as soon as the
/// accumulated frame crosses the limit.
async fn read_frame<R>(reader: &mut R, max: usize) -> std::io::Result<Option<Vec<u8>>>
where
    R: AsyncBufRead + Unpin,
{
    let mut frame = Vec::new();
    loop {
        let available = reader.fill_buf().await?;
        if available.is_empty() {
            return Ok((!frame.is_empty()).then_some(frame));
        }
        match available.iter().position(|byte| *byte == b'\n') {
            Some(position) => {
                if frame.len().saturating_add(position) > max {
                    return Err(frame_too_large(max));
                }
                frame.extend_from_slice(&available[..position]);
                reader.consume(position + 1);
                return Ok(Some(frame));
            }
            None => {
                if frame.len().saturating_add(available.len()) > max {
                    return Err(frame_too_large(max));
                }
                frame.extend_from_slice(available);
                let length = available.len();
                reader.consume(length);
            }
        }
    }
}

fn frame_too_large(max: usize) -> std::io::Error {
    std::io::Error::new(
        std::io::ErrorKind::InvalidData,
        format!("plugin frame exceeds {max} bytes or has no newline"),
    )
}

async fn write_message(stdin: &Arc<Mutex<ChildStdin>>, message: &HostMessage<'_>) -> Result<()> {
    let mut bytes = serde_json::to_vec(message)?;
    bytes.push(b'\n');
    let mut stdin = stdin.lock().await;
    stdin
        .write_all(&bytes)
        .await
        .map_err(|error| Error::Config(format!("cannot write to plugin worker: {error}")))?;
    stdin
        .flush()
        .await
        .map_err(|error| Error::Config(format!("cannot flush plugin worker stdin: {error}")))?;
    Ok(())
}

async fn fail_pending(pending: &Pending, message: &str) {
    for (_, sender) in std::mem::take(&mut *pending.lock().await) {
        let _ = sender
            .send(WorkerStreamItem::Result(Err(Error::Provider(
                message.into(),
            ))))
            .await;
    }
}

fn recorded_network_headers(params: &serde_json::Value) -> serde_json::Value {
    let mut recorded_headers = serde_json::Map::new();
    if let Some(headers) = params.get("headers").and_then(serde_json::Value::as_object) {
        for (name, value) in headers {
            let Some(value) = value.as_str() else {
                continue;
            };
            if !crate::model::is_sensitive_header(name) {
                recorded_headers.insert(name.clone(), value.into());
            }
        }
    }
    serde_json::Value::Object(recorded_headers)
}

/// Returns the exact bytes `reqwest` will send.
///
/// The plugin host API accepts the body as a string, so this is UTF-8 by
/// construction; recording it as-is keeps the snapshot identical to the wire
/// payload instead of re-serializing a parsed JSON value.
fn recorded_network_body(params: &serde_json::Value) -> Bytes {
    params
        .get("body")
        .and_then(serde_json::Value::as_str)
        .map(|body| Bytes::copy_from_slice(body.as_bytes()))
        .unwrap_or_default()
}

impl HostContext {
    async fn call(
        &self,
        request_id: &str,
        method: &str,
        params: serde_json::Value,
    ) -> Result<serde_json::Value> {
        // Bound host calls across every invocation of this plugin. Acquiring
        // here covers fetch, stream open/read/close without each branch having
        // to remember the limit.
        let _permit = self
            .calls
            .acquire()
            .await
            .map_err(|_| Error::Provider("plugin host is shutting down".into()))?;
        match method {
            "network.fetch" => self.fetch(request_id, params).await,
            "network.stream.open" => self.stream_open(request_id, params).await,
            "network.stream.read" => self.stream_read(params).await,
            "network.stream.close" => {
                self.close_stream(required_string(&params, "streamId")?)
                    .await;
                Ok(serde_json::Value::Null)
            }
            "observability.request" => self.observe_request(request_id, &params).await,
            "observability.response_headers" => {
                self.observe_response_headers(request_id, &params).await
            }
            "observability.response_chunk" => {
                self.observe_response_chunk(request_id, &params).await
            }
            _ => Err(Error::Protocol(format!(
                "unsupported plugin host method: {method}"
            ))),
        }
    }

    /// Drops every open stream owned by an invocation. Called when the
    /// invocation finishes or is cancelled, so the network permits return even
    /// if the plugin forgot `network.stream.close`.
    async fn close_invocation_streams(&self, request_id: &str) {
        let owned = self.stream_owners.lock().await.remove(request_id);
        let Some(stream_ids) = owned else {
            return;
        };
        let mut streams = self.streams.lock().await;
        for stream_id in stream_ids {
            streams.remove(&stream_id);
        }
    }

    async fn finish_invocation(&self, request_id: &str) {
        self.invocations.lock().await.remove(request_id);
        self.close_invocation_streams(request_id).await;
    }

    async fn close_stream(&self, stream_id: &str) {
        self.streams.lock().await.remove(stream_id);
        let mut owners = self.stream_owners.lock().await;
        for owned in owners.values_mut() {
            owned.remove(stream_id);
        }
    }

    async fn observe_request(
        &self,
        request_id: &str,
        params: &serde_json::Value,
    ) -> Result<serde_json::Value> {
        let invocation = self.invocations.lock().await.get(request_id).cloned();
        if let Some(recorder) = invocation.and_then(|state| state.claim_observability_recorder()) {
            let headers = recorded_network_headers(params);
            let body = recorded_network_body(params);
            recorder.request(headers, body).await?;
        }
        Ok(serde_json::Value::Null)
    }

    async fn observe_response_headers(
        &self,
        request_id: &str,
        params: &serde_json::Value,
    ) -> Result<serde_json::Value> {
        let Some(status) = params
            .get("status")
            .and_then(serde_json::Value::as_u64)
            .and_then(|value| u16::try_from(value).ok())
        else {
            return Ok(serde_json::Value::Null);
        };
        let invocation = self.invocations.lock().await.get(request_id).cloned();
        if let Some(recorder) = invocation.and_then(|state| state.observability_recorder()) {
            recorder.response_headers(status).await?;
        }
        Ok(serde_json::Value::Null)
    }

    async fn observe_response_chunk(
        &self,
        request_id: &str,
        params: &serde_json::Value,
    ) -> Result<serde_json::Value> {
        let Some(chunk) = params.get("chunk").and_then(serde_json::Value::as_str) else {
            return Ok(serde_json::Value::Null);
        };
        if chunk.is_empty() || chunk.len() as u64 > MAX_NETWORK_RESPONSE_BYTES {
            return Ok(serde_json::Value::Null);
        }
        let invocation = self.invocations.lock().await.get(request_id).cloned();
        if let Some(recorder) = invocation.and_then(|state| state.observability_recorder()) {
            recorder.response_chunk(chunk.as_bytes()).await?;
        }
        Ok(serde_json::Value::Null)
    }

    /// Builds (or reuses) the client for one allowlisted host.
    ///
    /// The host is resolved once and pinned with `resolve_to_addrs`, so a later
    /// DNS answer cannot redirect the request to another address (rebinding).
    /// Every resolved address must be public: a plugin manifest may list a
    /// name, but it must not turn into a request to loopback, a private
    /// network, link-local metadata, or CGNAT space.
    async fn client(&self, host: &str, port: u16) -> Result<reqwest::Client> {
        // The pinned address includes the port, so the cache key must too: a
        // client built for `host:443` would send a URL on another port to 443.
        let key = format!("{host}:{port}");
        let mut clients = self.clients.lock().await;
        if let Some(client) = clients.get(&key) {
            return Ok(client.clone());
        }
        let addresses = self.resolve_addresses(host, port).await?;
        let client = crate::network::client_builder(&self.store)
            .await?
            .redirect(reqwest::redirect::Policy::none())
            .connect_timeout(Duration::from_secs(30))
            .resolve_to_addrs(host, &addresses)
            .build()?;
        clients.insert(key, client.clone());
        Ok(client)
    }

    async fn resolve_addresses(&self, host: &str, port: u16) -> Result<Vec<SocketAddr>> {
        #[cfg(test)]
        if let Some(addresses) = &self.pinned_addresses {
            return Ok(addresses.as_ref().clone());
        }
        let addresses = tokio::net::lookup_host((host, port))
            .await
            .map_err(|error| {
                Error::Config(format!("plugin host '{host}' cannot be resolved: {error}"))
            })?
            .collect::<Vec<_>>();
        if addresses.is_empty() {
            return Err(Error::Config(format!(
                "plugin host '{host}' resolved to no addresses"
            )));
        }
        if let Some(address) = addresses.iter().find(|address| !is_public_ip(address.ip())) {
            return Err(Error::Config(format!(
                "plugin host '{host}' resolves to non-public address {address}"
            )));
        }
        Ok(addresses)
    }

    async fn request(
        &self,
        request_id: &str,
        params: &serde_json::Value,
    ) -> Result<(
        reqwest::RequestBuilder,
        CancellationToken,
        Option<CallRecorder>,
    )> {
        let raw_url = required_string(params, "url")?;
        let url = url::Url::parse(raw_url)
            .map_err(|error| Error::Config(format!("invalid plugin network URL: {error}")))?;
        if url.scheme() != "https" || !url.username().is_empty() || url.password().is_some() {
            return Err(Error::Config(
                "plugin network URL must be HTTPS without credentials".into(),
            ));
        }
        let host = url
            .host_str()
            .ok_or_else(|| Error::Config("plugin network URL has no host".into()))?
            .trim_end_matches('.')
            .to_ascii_lowercase();
        if !self.network_hosts.contains(&host) {
            return Err(Error::Config(format!(
                "plugin '{}' cannot access host '{host}'",
                self.plugin_id
            )));
        }
        let method = params
            .get("method")
            .and_then(serde_json::Value::as_str)
            .unwrap_or("GET")
            .parse::<reqwest::Method>()
            .map_err(|error| Error::Config(format!("invalid plugin HTTP method: {error}")))?;
        let port = url
            .port_or_known_default()
            .ok_or_else(|| Error::Config("plugin network URL has no port".into()))?;
        let client = self.client(&host, port).await?;
        let mut request = client.request(method, url);
        if let Some(headers) = params.get("headers").and_then(serde_json::Value::as_object) {
            for (name, value) in headers {
                let value = value.as_str().ok_or_else(|| {
                    Error::Config(format!("plugin HTTP header '{name}' must be a string"))
                })?;
                request = request.header(name, value);
            }
        }
        let body = recorded_network_body(params);
        if !body.is_empty() {
            request = request.body(body.clone());
        }
        let invocation = self.invocations.lock().await.get(request_id).cloned();
        let cancellation = invocation
            .as_ref()
            .map(|state| state.cancellation.clone())
            .unwrap_or_default();
        let recorder = invocation.and_then(|state| state.claim_recorder());
        if let Some(recorder) = &recorder {
            let headers = recorded_network_headers(params);
            recorder.request(headers, body).await?;
        }
        Ok((request, cancellation, recorder))
    }

    async fn fetch(
        &self,
        request_id: &str,
        params: serde_json::Value,
    ) -> Result<serde_json::Value> {
        let (request, cancellation, recorder) = self.request(request_id, &params).await?;
        // A fetch holds a network permit for the whole request/response, like a
        // stream does. The host-call semaphore alone would still allow one
        // plugin to keep sixteen 16 MiB bodies in flight.
        let _permit = self
            .network
            .clone()
            .acquire_owned()
            .await
            .map_err(|_| Error::Provider("plugin network is shutting down".into()))?;
        let request = request.timeout(Duration::from_secs(60));
        let response = tokio::select! {
            _ = cancellation.cancelled() => return Err(Error::Cancelled),
            response = request.send() => response?,
        };
        let status = response.status().as_u16();
        if let Some(recorder) = &recorder {
            recorder.response_headers(status).await?;
        }
        if response
            .content_length()
            .is_some_and(|size| size > MAX_NETWORK_RESPONSE_BYTES)
        {
            return Err(Error::Provider(
                "plugin network response is larger than allowed".into(),
            ));
        }
        let headers = header_map(&response);
        let body = tokio::select! {
            _ = cancellation.cancelled() => return Err(Error::Cancelled),
            body = response.bytes() => body?,
        };
        if body.len() as u64 > MAX_NETWORK_RESPONSE_BYTES {
            return Err(Error::Provider(
                "plugin network response is larger than allowed".into(),
            ));
        }
        if let Some(recorder) = &recorder {
            recorder.response_chunk(&body).await?;
        }
        Ok(
            serde_json::json!({ "status": status, "headers": headers, "body": String::from_utf8_lossy(&body) }),
        )
    }

    /// 打开流式响应:立即返回状态与响应头,响应体按行经 stream.read 拉取。
    async fn stream_open(
        &self,
        request_id: &str,
        params: serde_json::Value,
    ) -> Result<serde_json::Value> {
        let (request, cancellation, recorder) = self.request(request_id, &params).await?;
        // Hold the network permit for the lifetime of the stream. Releasing it
        // when the response ends (or the invocation is cancelled) is what keeps
        // a plugin from opening unlimited concurrent connections.
        let permit = self
            .network
            .clone()
            .acquire_owned()
            .await
            .map_err(|_| Error::Provider("plugin network is shutting down".into()))?;
        let response = tokio::select! {
            _ = cancellation.cancelled() => return Err(Error::Cancelled),
            response = request.send() => response?,
        };
        let status = response.status().as_u16();
        if let Some(recorder) = &recorder {
            recorder.response_headers(status).await?;
        }
        let headers = header_map(&response);
        let (sender, receiver) = mpsc::channel::<Result<String>>(256);
        tokio::spawn(async move {
            use futures_util::StreamExt;
            let mut body = response.bytes_stream();
            let mut buffered = Vec::<u8>::new();
            let mut total = 0_u64;
            loop {
                let chunk = tokio::select! {
                    _ = cancellation.cancelled() => {
                        let _ = sender.send(Err(Error::Cancelled)).await;
                        return;
                    }
                    chunk = body.next() => chunk,
                };
                let Some(chunk) = chunk else { break };
                let chunk = match chunk {
                    Ok(chunk) => chunk,
                    Err(error) => {
                        let _ = sender.send(Err(Error::from(error))).await;
                        return;
                    }
                };
                total += chunk.len() as u64;
                if total > MAX_STREAM_BYTES {
                    let _ = sender
                        .send(Err(Error::Provider(
                            "plugin network stream is larger than allowed".into(),
                        )))
                        .await;
                    return;
                }
                if let Some(recorder) = &recorder {
                    if let Err(error) = recorder.response_chunk(&chunk).await {
                        let _ = sender.send(Err(error)).await;
                        return;
                    }
                }
                buffered.extend_from_slice(&chunk);
                if buffered.len() > MAX_STREAM_LINE_BYTES
                    && !buffered[..MAX_STREAM_LINE_BYTES].contains(&b'\n')
                {
                    let _ = sender
                        .send(Err(Error::Provider(
                            "plugin network stream line is larger than allowed".into(),
                        )))
                        .await;
                    return;
                }
                while let Some(position) = buffered.iter().position(|byte| *byte == b'\n') {
                    let mut line = buffered.drain(..=position).collect::<Vec<u8>>();
                    line.pop();
                    if line.last() == Some(&b'\r') {
                        line.pop();
                    }
                    if sender
                        .send(Ok(String::from_utf8_lossy(&line).into_owned()))
                        .await
                        .is_err()
                    {
                        return;
                    }
                }
            }
            if !buffered.is_empty() {
                let _ = sender
                    .send(Ok(String::from_utf8_lossy(&buffered).into_owned()))
                    .await;
            }
        });
        let stream_id = uuid::Uuid::new_v4().to_string();
        self.streams.lock().await.insert(
            stream_id.clone(),
            Arc::new(Mutex::new(StreamEntry {
                receiver,
                _permit: permit,
            })),
        );
        self.stream_owners
            .lock()
            .await
            .entry(request_id.to_owned())
            .or_default()
            .insert(stream_id.clone());
        Ok(serde_json::json!({
            "streamId": stream_id,
            "status": status,
            "headers": headers,
        }))
    }

    async fn stream_read(&self, params: serde_json::Value) -> Result<serde_json::Value> {
        let stream_id = required_string(&params, "streamId")?;
        let lines_handle = self
            .streams
            .lock()
            .await
            .get(stream_id)
            .cloned()
            .ok_or_else(|| Error::Protocol(format!("unknown plugin stream: {stream_id}")))?;
        let mut entry = lines_handle.lock().await;
        let mut lines = Vec::new();
        match entry.receiver.recv().await {
            Some(Ok(line)) => lines.push(line),
            Some(Err(error)) => {
                drop(entry);
                self.close_stream(stream_id).await;
                return Err(error);
            }
            None => {
                drop(entry);
                self.close_stream(stream_id).await;
                return Ok(serde_json::json!({ "lines": [], "done": true }));
            }
        }
        // 把已就绪的行一并带走,减少往返。
        while lines.len() < 256 {
            match entry.receiver.try_recv() {
                Ok(Ok(line)) => lines.push(line),
                Ok(Err(error)) => {
                    drop(entry);
                    self.close_stream(stream_id).await;
                    return Err(error);
                }
                Err(_) => break,
            }
        }
        Ok(serde_json::json!({ "lines": lines, "done": false }))
    }
}

/// True for addresses a plugin manifest must not reach.
///
/// The allowlist names a host, not an address, so this is what stops a name
/// that resolves to loopback, the local network, link-local metadata, CGNAT,
/// multicast, or documentation ranges from turning into an SSRF primitive.
fn is_public_ip(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(ip) => {
            let octets = ip.octets();
            !(ip.is_private()
                || ip.is_loopback()
                || ip.is_link_local()
                || ip.is_broadcast()
                || ip.is_documentation()
                || ip.is_unspecified()
                || ip.is_multicast()
                || octets[0] == 0
                || (octets[0] == 100 && (64..=127).contains(&octets[1])))
        }
        IpAddr::V6(ip) => {
            // IPv4-mapped (`::ffff:127.0.0.1`) and IPv4-compatible addresses
            // carry an IPv4 destination inside an IPv6 literal. Checking only
            // the IPv6 predicates would let a mapped loopback or private
            // address through, so unwrap to the embedded address first.
            if let Some(mapped) = ip.to_ipv4() {
                return is_public_ip(IpAddr::V4(mapped));
            }
            !(ip.is_loopback()
                || ip.is_unspecified()
                || ip.is_unique_local()
                || ip.is_unicast_link_local()
                || ip.is_multicast())
        }
    }
}

fn header_map(response: &reqwest::Response) -> std::collections::BTreeMap<String, String> {
    response
        .headers()
        .iter()
        .filter_map(|(name, value)| {
            value
                .to_str()
                .ok()
                .map(|value| (name.to_string(), value.to_string()))
        })
        .collect()
}

fn required_string<'a>(params: &'a serde_json::Value, key: &str) -> Result<&'a str> {
    params
        .get(key)
        .and_then(serde_json::Value::as_str)
        .ok_or_else(|| Error::Protocol(format!("plugin host call requires string '{key}'")))
}

#[cfg(test)]
mod tests {
    use crate::{
        model::{NewLlmCall, ProviderType},
        provider::{CallRecorder, FinishReason},
        storage::Store,
    };

    use super::*;

    async fn recorder(detailed: bool, call_id: &str) -> (tempfile::TempDir, Store, CallRecorder) {
        let directory = tempfile::tempdir().unwrap();
        let store = Store::connect(&format!(
            "sqlite://{}",
            directory.path().join("test.db").display()
        ))
        .await
        .unwrap();
        store.set_detailed_logging(detailed).await.unwrap();
        let recorder = CallRecorder::start(
            store.clone(),
            NewLlmCall {
                call_id: call_id.into(),
                run_id: "run".into(),
                conversation_id: "conversation".into(),
                provider_call_index: 0,
                model_hash: "plugin:test/provider/model".into(),
                provider_type: ProviderType::Plugin,
                provider_url: "plugin://test/provider".into(),
                request_type: ProviderType::Plugin,
                request_url: "plugin://test/provider".into(),
                model_id: "model".into(),
                display_name: "Model".into(),
                reasoning_effort: None,
                fast: false,
                message_count: 1,
                tool_count: 0,
                detailed: false,
            },
        )
        .await
        .unwrap();
        (directory, store, recorder)
    }

    fn network_params() -> serde_json::Value {
        serde_json::json!({
            "url": "https://example.com/v1/responses",
            "method": "POST",
            "headers": {
                "Authorization": "Bearer secret",
                "X-Api-Key": "secret-key",
                "Cookie": "session=secret",
                "content-type": "application/json",
                "x-client-request-id": "request-1"
            },
            "body": "{\"model\":\"test\",\"stream\":true}"
        })
    }

    async fn host_with_recorder(store: Store, recorder: CallRecorder) -> HostContext {
        let invocations = Arc::new(Mutex::new(HashMap::new()));
        invocations.lock().await.insert(
            "invocation".into(),
            Arc::new(InvocationState {
                cancellation: CancellationToken::new(),
                recorder: Some(recorder),
                recorder_claimed: AtomicBool::new(false),
                observability_claimed: AtomicBool::new(false),
            }),
        );
        HostContext {
            plugin_id: "test".into(),
            network_hosts: Arc::new(HashSet::from(["example.com".into()])),
            store,
            invocations,
            streams: Arc::new(Mutex::new(HashMap::new())),
            stream_owners: Arc::new(Mutex::new(HashMap::new())),
            calls: Arc::new(Semaphore::new(MAX_CONCURRENT_HOST_CALLS)),
            network: Arc::new(Semaphore::new(MAX_CONCURRENT_NETWORK_CALLS)),
            clients: Arc::new(Mutex::new(HashMap::new())),
            pinned_addresses: Some(Arc::new(vec!["8.8.8.8:443".parse().unwrap()])),
        }
    }

    #[test]
    fn recorded_plugin_request_omits_sensitive_headers() {
        let params = network_params();
        let headers = recorded_network_headers(&params);
        let body: serde_json::Value =
            serde_json::from_slice(&recorded_network_body(&params)).unwrap();

        assert_eq!(
            headers,
            serde_json::json!({
                "content-type": "application/json",
                "x-client-request-id": "request-1"
            })
        );
        assert_eq!(body, serde_json::json!({ "model": "test", "stream": true }));
    }

    #[tokio::test]
    async fn observability_host_calls_persist_direct_plugin_request_and_response() {
        let (_directory, store, recorder) = recorder(true, "direct-opencode-plugin").await;
        let host = host_with_recorder(store.clone(), recorder.clone()).await;

        host.call("invocation", "observability.request", network_params())
            .await
            .unwrap();
        host.call(
            "invocation",
            "observability.response_headers",
            serde_json::json!({ "status": 200 }),
        )
        .await
        .unwrap();
        host.call(
            "invocation",
            "observability.response_chunk",
            serde_json::json!({ "chunk": "data: {\"choices\":[]}\n\n" }),
        )
        .await
        .unwrap();
        host.call(
            "invocation",
            "observability.response_chunk",
            serde_json::json!({ "chunk": "data: [DONE]\n\n" }),
        )
        .await
        .unwrap();
        recorder.completed(FinishReason::Stop).await.unwrap();

        let summary = store
            .llm_call("direct-opencode-plugin")
            .await
            .unwrap()
            .expect("call summary");
        assert_eq!(summary.http_status, Some(200));
        let request = store
            .llm_call_request("direct-opencode-plugin")
            .await
            .unwrap()
            .expect("recorded request");
        assert!(request.headers.get("Authorization").is_none());
        assert_eq!(request.headers["content-type"], "application/json");
        assert_eq!(request.body["model"], "test");

        let chunks = store
            .llm_call_chunks("direct-opencode-plugin")
            .await
            .unwrap();
        assert_eq!(chunks.len(), 2);
        assert!(chunks[0].data.contains("choices"));
        assert!(chunks[1].data.contains("[DONE]"));
    }

    #[tokio::test]
    async fn detailed_plugin_network_recording_persists_request_and_raw_response() {
        let (_directory, store, recorder) = recorder(true, "detailed-plugin").await;
        let host = host_with_recorder(store.clone(), recorder.clone()).await;
        let params = network_params();
        let (_, _, first_recorder) = host.request("invocation", &params).await.unwrap();
        let (_, _, second_recorder) = host.request("invocation", &params).await.unwrap();
        let body: serde_json::Value =
            serde_json::from_slice(&recorded_network_body(&params)).unwrap();

        assert!(first_recorder.is_some());
        assert!(second_recorder.is_none());
        recorder.response_headers(200).await.unwrap();
        recorder
            .response_chunk(b"data: {\"type\":\"response.created\"}\n\n")
            .await
            .unwrap();
        recorder.response_chunk(b"data: [DONE]\n\n").await.unwrap();
        recorder.completed(FinishReason::Stop).await.unwrap();

        let request = store
            .llm_call_request("detailed-plugin")
            .await
            .unwrap()
            .unwrap();
        assert_eq!(
            request.headers,
            serde_json::json!({
                "content-type": "application/json",
                "x-client-request-id": "request-1"
            })
        );
        assert_eq!(request.body, body);
        let chunks = store.llm_call_chunks("detailed-plugin").await.unwrap();
        let expected_response = "data: {\"type\":\"response.created\"}\n\ndata: [DONE]\n\n";
        assert_eq!(chunks.len(), 2);
        assert_eq!(
            chunks
                .iter()
                .map(|chunk| chunk.data.as_str())
                .collect::<String>(),
            expected_response
        );
        let summary = store.llm_call("detailed-plugin").await.unwrap().unwrap();
        assert_eq!(summary.http_status, Some(200));
        assert_eq!(summary.stream_event_count, 2);
        assert_eq!(summary.response_bytes, expected_response.len() as i64);
        assert!(summary.detailed);
    }

    #[tokio::test]
    async fn standard_plugin_network_recording_keeps_metrics_without_payloads() {
        let (_directory, store, recorder) = recorder(false, "standard-plugin").await;
        let host = host_with_recorder(store.clone(), recorder.clone()).await;
        let params = network_params();
        let request_bytes = recorded_network_body(&params).len() as i64;
        let response = b"data: [DONE]\n\n";

        let (_, _, observed) = host.request("invocation", &params).await.unwrap();
        assert!(observed.is_some());
        recorder.response_headers(204).await.unwrap();
        recorder.response_chunk(response).await.unwrap();
        recorder.completed(FinishReason::Stop).await.unwrap();

        assert!(store
            .llm_call_request("standard-plugin")
            .await
            .unwrap()
            .is_none());
        assert!(store
            .llm_call_chunks("standard-plugin")
            .await
            .unwrap()
            .is_empty());
        let summary = store.llm_call("standard-plugin").await.unwrap().unwrap();
        assert_eq!(summary.http_status, Some(204));
        assert_eq!(summary.request_bytes, Some(request_bytes));
        assert_eq!(summary.response_bytes, response.len() as i64);
        assert_eq!(summary.stream_event_count, 1);
        assert!(!summary.detailed);
    }

    #[tokio::test]
    async fn frames_without_a_newline_stop_at_the_limit() {
        let data = vec![b'a'; MAX_WORKER_FRAME_BYTES + 1];
        let mut reader = BufReader::new(data.as_slice());
        let error = read_frame(&mut reader, MAX_WORKER_FRAME_BYTES)
            .await
            .unwrap_err();
        assert_eq!(error.kind(), std::io::ErrorKind::InvalidData);
    }

    #[tokio::test]
    async fn frames_across_reader_chunks_are_reassembled() {
        let mut data = b"{\"type\":\"event\"}".to_vec();
        data.push(b'\n');
        data.extend_from_slice(b"second");
        let mut reader = BufReader::with_capacity(4, data.as_slice());
        assert_eq!(
            read_frame(&mut reader, MAX_WORKER_FRAME_BYTES)
                .await
                .unwrap()
                .unwrap(),
            b"{\"type\":\"event\"}"
        );
        assert_eq!(
            read_frame(&mut reader, MAX_WORKER_FRAME_BYTES)
                .await
                .unwrap()
                .unwrap(),
            b"second"
        );
        assert!(read_frame(&mut reader, MAX_WORKER_FRAME_BYTES)
            .await
            .unwrap()
            .is_none());
    }

    #[test]
    fn plugin_hosts_may_not_resolve_into_local_or_shared_ranges() {
        for blocked in [
            "127.0.0.1",
            "10.1.2.3",
            "172.16.0.1",
            "192.168.1.1",
            "169.254.169.254",
            "100.64.0.1",
            "0.0.0.0",
            "::1",
            "fd00::1",
            "fe80::1",
            "::ffff:127.0.0.1",
            "::ffff:10.1.2.3",
            "::ffff:169.254.169.254",
        ] {
            assert!(!is_public_ip(blocked.parse().unwrap()), "{blocked}");
        }
        for allowed in [
            "8.8.8.8",
            "1.1.1.1",
            "2606:4700:4700::1111",
            "::ffff:8.8.8.8",
        ] {
            assert!(is_public_ip(allowed.parse().unwrap()), "{allowed}");
        }
    }

    #[tokio::test]
    async fn fetching_waits_for_a_network_permit() {
        let (_directory, store, recorder) = recorder(false, "fetch-permit").await;
        let host = host_with_recorder(store, recorder).await;
        // Drain every permit: a fetch must wait before it opens a connection,
        // exactly like a stream does.
        let mut permits = Vec::new();
        for _ in 0..MAX_CONCURRENT_NETWORK_CALLS {
            permits.push(host.network.clone().acquire_owned().await.unwrap());
        }
        let result = tokio::time::timeout(
            std::time::Duration::from_millis(50),
            host.fetch("invocation", network_params()),
        )
        .await;
        assert!(
            result.is_err(),
            "fetch must wait for a network permit instead of connecting"
        );
        drop(permits);
    }

    #[tokio::test]
    async fn finishing_an_invocation_releases_its_streams_and_permits() {
        let (_directory, store, recorder) = recorder(false, "streams").await;
        let host = host_with_recorder(store, recorder).await;
        let (_, receiver) = mpsc::channel::<Result<String>>(1);
        let permit = host.network.clone().acquire_owned().await.unwrap();
        host.streams.lock().await.insert(
            "stream".into(),
            Arc::new(Mutex::new(StreamEntry {
                receiver,
                _permit: permit,
            })),
        );
        host.stream_owners
            .lock()
            .await
            .entry("invocation".into())
            .or_default()
            .insert("stream".into());
        assert_eq!(
            host.network.available_permits(),
            MAX_CONCURRENT_NETWORK_CALLS - 1
        );

        host.finish_invocation("invocation").await;

        assert!(host.streams.lock().await.is_empty());
        assert!(host.stream_owners.lock().await.is_empty());
        assert!(host.invocations.lock().await.is_empty());
        assert_eq!(
            host.network.available_permits(),
            MAX_CONCURRENT_NETWORK_CALLS
        );
    }
}
