//! Pure-Rust runtime for AstrLink Guard (`QuantumNous/astrlink-guard`, Apache-2.0),
//! a 39 MB int8 Multilingual-MiniLM (12-layer BERT) token classifier for Chinese
//! and English PII/secrets in free text.
//!
//! Architecture:
//! - Downloaded on demand through `NetworkClients::default_client()` with per-file SHA-256 verification.
//! - Zero external native runtime: parses ONNX initializers directly, tokenizes with the
//!   workspace `tokenizers` crate, and runs quantized int8 matmuls in parallel via `rayon`.
//! - Caches results per text SHA-256 so repeated multi-turn conversation prefixes incur zero inference.
//! - Automatically unloads weights after 5 minutes of inactivity and degrades gracefully on timeout.
use std::{
    collections::{HashMap, VecDeque},
    fs,
    path::{Path, PathBuf},
    sync::Arc,
    time::{Duration, Instant},
};

use futures_util::StreamExt;
use parking_lot::Mutex;
use rayon::prelude::*;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use tokenizers::Tokenizer;

use crate::{config, network::NetworkClients, Error, Result};

use super::rules::{Finder, Span};

const MODEL_ID: &str = "astrlink-guard";
const MODEL_REV: &str = "7216b6a3b897ef903d4b1ba367ae6fb95b0fa5e4";
const MODEL_BASE_URL: &str = "https://huggingface.co/QuantumNous/astrlink-guard/resolve/";
const IDLE_UNLOAD_AFTER: Duration = Duration::from_secs(5 * 60);
const INFERENCE_TIMEOUT: Duration = Duration::from_secs(2);
const MAX_RESULT_CACHE: usize = 4_096;
const MAX_CHUNK_BYTES: usize = 32 * 1024;
const FLOOR_SCORE: f64 = 0.5;

const HIDDEN: usize = 384;
const HEADS: usize = 12;
const INTER: usize = 1536;
const LAYERS: usize = 12;
const MAX_POS: usize = 512;
const WINDOW_TOKENS: usize = 510;
const WINDOW_OVERLAP: usize = 64;

struct PinnedFile {
    repo_path: &'static str,
    file_name: &'static str,
    size: u64,
    sha256: &'static str,
}

const MODEL_FILES: &[PinnedFile] = &[
    PinnedFile {
        repo_path: "int8/model_int8.onnx",
        file_name: "model_int8.onnx",
        size: 330_781,
        sha256: "0a070d3113615e33ba3b84d6bd486f663a377c04c4b056e7381732179f51832a",
    },
    PinnedFile {
        repo_path: "int8/model_int8.onnx_data",
        file_name: "model_int8.onnx_data",
        size: 37_124_608,
        sha256: "0ba34216ceead01e0ae2dfd8e46d52b67e7aee80b04f722d9b758613a91c0067",
    },
    PinnedFile {
        repo_path: "int8/tokenizer.json",
        file_name: "tokenizer.json",
        size: 1_502_881,
        sha256: "0cf3b235ef125658015a6c8026a5fe6f28088bf825101a990ec18a10200feef4",
    },
];

const LABELS: &[&str] = &[
    "O",
    "B-email",
    "I-email",
    "B-phone",
    "I-phone",
    "B-account",
    "I-account",
    "B-payment_card",
    "I-payment_card",
    "B-ip_address",
    "I-ip_address",
    "B-url",
    "I-url",
    "B-common_secret",
    "I-common_secret",
    "B-private_address",
    "I-private_address",
    "B-private_date",
    "I-private_date",
    "B-private_person",
    "I-private_person",
];

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum LocalModelState {
    NotDownloaded,
    Downloading,
    Ready,
    Error,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct LocalModelStatus {
    pub model_id: String,
    pub state: LocalModelState,
    pub downloaded_bytes: u64,
    pub total_bytes: u64,
    pub loaded: bool,
    pub error: Option<String>,
}

#[derive(Clone, Debug)]
struct RawModelSpan {
    start: usize,
    end: usize,
    label: &'static str,
    score: f64,
}

struct DownloadState {
    downloading: bool,
    downloaded_bytes: u64,
    error: Option<String>,
}

struct ResultCache {
    map: HashMap<[u8; 32], Vec<RawModelSpan>>,
    order: VecDeque<[u8; 32]>,
}

impl ResultCache {
    fn new() -> Self {
        Self {
            map: HashMap::new(),
            order: VecDeque::new(),
        }
    }

    fn get(&self, key: &[u8; 32]) -> Option<Vec<RawModelSpan>> {
        self.map.get(key).cloned()
    }

    fn insert(&mut self, key: [u8; 32], spans: Vec<RawModelSpan>) {
        if let std::collections::hash_map::Entry::Occupied(mut e) = self.map.entry(key) {
            e.insert(spans);
            return;
        }
        if self.order.len() >= MAX_RESULT_CACHE {
            if let Some(old) = self.order.pop_front() {
                self.map.remove(&old);
            }
        }
        self.order.push_back(key);
        self.map.insert(key, spans);
    }
}

struct LoadedSlot {
    model: Option<Arc<GuardModel>>,
    last_used: Option<Instant>,
}

pub(crate) struct LocalModelRuntime {
    dir: PathBuf,
    download: Arc<Mutex<DownloadState>>,
    loaded: Arc<Mutex<LoadedSlot>>,
    cache: Arc<Mutex<ResultCache>>,
}

impl LocalModelRuntime {
    pub(crate) fn managed() -> Self {
        let dir = config::cache_dir()
            .unwrap_or_else(|_| std::env::temp_dir().join("crbyok-cache"))
            .join("redaction")
            .join(MODEL_ID)
            .join(&MODEL_REV[..12]);
        Self::at_dir(dir)
    }

    pub(crate) fn at_dir(dir: PathBuf) -> Self {
        Self {
            dir,
            download: Arc::new(Mutex::new(DownloadState {
                downloading: false,
                downloaded_bytes: 0,
                error: None,
            })),
            loaded: Arc::new(Mutex::new(LoadedSlot {
                model: None,
                last_used: None,
            })),
            cache: Arc::new(Mutex::new(ResultCache::new())),
        }
    }

    pub(crate) fn total_bytes() -> u64 {
        MODEL_FILES.iter().map(|f| f.size).sum()
    }

    pub(crate) fn is_installed(&self) -> bool {
        MODEL_FILES.iter().all(|f| {
            fs::metadata(self.dir.join(f.file_name))
                .map(|m| m.len() == f.size)
                .unwrap_or(false)
        })
    }

    pub(crate) fn status(&self) -> LocalModelStatus {
        self.maybe_unload_idle();
        let total = Self::total_bytes();
        let loaded = self.loaded.lock().model.is_some();
        let dl = self.download.lock();
        if dl.downloading {
            return LocalModelStatus {
                model_id: MODEL_ID.to_owned(),
                state: LocalModelState::Downloading,
                downloaded_bytes: dl.downloaded_bytes.min(total),
                total_bytes: total,
                loaded,
                error: None,
            };
        }
        if self.is_installed() {
            return LocalModelStatus {
                model_id: MODEL_ID.to_owned(),
                state: LocalModelState::Ready,
                downloaded_bytes: total,
                total_bytes: total,
                loaded,
                error: None,
            };
        }
        if let Some(error) = dl.error.clone() {
            return LocalModelStatus {
                model_id: MODEL_ID.to_owned(),
                state: LocalModelState::Error,
                downloaded_bytes: dl.downloaded_bytes,
                total_bytes: total,
                loaded: false,
                error: Some(error),
            };
        }
        LocalModelStatus {
            model_id: MODEL_ID.to_owned(),
            state: LocalModelState::NotDownloaded,
            downloaded_bytes: 0,
            total_bytes: total,
            loaded: false,
            error: None,
        }
    }

    /// Starts an asynchronous download of AstrLink Guard files if not already downloaded or running.
    pub(crate) fn start_download(&self, clients: NetworkClients) -> LocalModelStatus {
        if self.is_installed() {
            return self.status();
        }
        {
            let mut dl = self.download.lock();
            if dl.downloading {
                return LocalModelStatus {
                    model_id: MODEL_ID.to_owned(),
                    state: LocalModelState::Downloading,
                    downloaded_bytes: dl.downloaded_bytes,
                    total_bytes: Self::total_bytes(),
                    loaded: false,
                    error: None,
                };
            }
            dl.downloading = true;
            dl.downloaded_bytes = 0;
            dl.error = None;
        }

        let dir = self.dir.clone();
        let download = self.download.clone();
        tokio::spawn(async move {
            let result = download_all_files(&clients, &dir, &download).await;
            let mut dl = download.lock();
            dl.downloading = false;
            if let Err(error) = result {
                tracing::warn!(%error, "AstrLink Guard model download failed");
                dl.error = Some(error.to_string());
            } else {
                dl.downloaded_bytes = Self::total_bytes();
                dl.error = None;
            }
        });

        self.status()
    }

    /// Unloads weights from RAM and removes cached model files from disk.
    pub(crate) fn delete(&self) -> Result<LocalModelStatus> {
        {
            let mut slot = self.loaded.lock();
            slot.model = None;
            slot.last_used = None;
        }
        {
            let mut cache = self.cache.lock();
            cache.map.clear();
            cache.order.clear();
        }
        if self.dir.exists() {
            fs::remove_dir_all(&self.dir)?;
        }
        let mut dl = self.download.lock();
        dl.downloaded_bytes = 0;
        dl.error = None;
        drop(dl);
        Ok(self.status())
    }

    fn maybe_unload_idle(&self) {
        let mut slot = self.loaded.lock();
        if slot.model.is_some()
            && slot
                .last_used
                .is_some_and(|t| t.elapsed() >= IDLE_UNLOAD_AFTER)
        {
            slot.model = None;
            slot.last_used = None;
        }
    }

    /// Runs local model inference on `texts`, returning `(spans_per_text, degraded)`.
    ///
    /// Degrades gracefully (returns empty spans with `degraded = true`) if the model
    /// is not downloaded, fails to load, or exceeds the 2-second inference budget.
    pub(super) async fn detect_batch(
        &self,
        texts: &[String],
        min_score: f64,
        cover_secrets: bool,
        cover_personal: bool,
    ) -> (Vec<Vec<Span>>, bool) {
        if texts.is_empty() || (!cover_secrets && !cover_personal) {
            return (vec![Vec::new(); texts.len()], false);
        }
        self.maybe_unload_idle();

        if !self.is_installed() {
            return (vec![Vec::new(); texts.len()], true);
        }

        // Check per-text SHA-256 cache first to avoid redundant inference on unchanged prefix history.
        let mut results: Vec<Option<Vec<RawModelSpan>>> = Vec::with_capacity(texts.len());
        let mut misses: Vec<(usize, [u8; 32], String)> = Vec::new();
        {
            let cache = self.cache.lock();
            for (idx, text) in texts.iter().enumerate() {
                if text.trim().is_empty() || text.len() > MAX_CHUNK_BYTES {
                    results.push(Some(Vec::new()));
                    continue;
                }
                let hash: [u8; 32] = Sha256::digest(text.as_bytes()).into();
                if let Some(cached) = cache.get(&hash) {
                    results.push(Some(cached));
                } else {
                    results.push(None);
                    misses.push((idx, hash, text.clone()));
                }
            }
        }

        let mut degraded = false;
        if !misses.is_empty() {
            let loaded = self.loaded.clone();
            let dir = self.dir.clone();
            let cache = self.cache.clone();
            let task =
                tokio::task::spawn_blocking(move || -> Result<Vec<(usize, Vec<RawModelSpan>)>> {
                    let model = get_or_load_model(&loaded, &dir)?;
                    let mut out = Vec::with_capacity(misses.len());
                    for (idx, hash, text) in misses {
                        let found = model.find(&text);
                        cache.lock().insert(hash, found.clone());
                        out.push((idx, found));
                    }
                    Ok(out)
                });

            match tokio::time::timeout(INFERENCE_TIMEOUT, task).await {
                Ok(Ok(Ok(computed))) => {
                    for (idx, raw) in computed {
                        results[idx] = Some(raw);
                    }
                }
                Ok(Ok(Err(error))) => {
                    tracing::warn!(%error, "AstrLink Guard inference failed; degrading to rules");
                    degraded = true;
                }
                Ok(Err(error)) => {
                    tracing::warn!(%error, "AstrLink Guard task panicked; degrading to rules");
                    degraded = true;
                }
                Err(_) => {
                    tracing::debug!("AstrLink Guard inference timed out; degrading to rules");
                    degraded = true;
                }
            }
        }

        let min_score = min_score.clamp(FLOOR_SCORE, 0.99);
        let mapped = texts
            .iter()
            .zip(results)
            .map(|(text, maybe_raw)| {
                let Some(raw_spans) = maybe_raw else {
                    return Vec::new();
                };
                filter_model_spans(text, &raw_spans, min_score, cover_secrets, cover_personal)
            })
            .collect();

        (mapped, degraded)
    }
}

fn get_or_load_model(loaded: &Arc<Mutex<LoadedSlot>>, dir: &Path) -> Result<Arc<GuardModel>> {
    {
        let mut slot = loaded.lock();
        if let Some(model) = slot.model.clone() {
            slot.last_used = Some(Instant::now());
            return Ok(model);
        }
    }
    let model = Arc::new(GuardModel::load(dir)?);
    let mut slot = loaded.lock();
    slot.model = Some(model.clone());
    slot.last_used = Some(Instant::now());
    Ok(model)
}

async fn download_all_files(
    clients: &NetworkClients,
    dir: &Path,
    download: &Arc<Mutex<DownloadState>>,
) -> Result<()> {
    tokio::fs::create_dir_all(dir).await?;
    let client = clients.default_client().await?;
    let mut completed_bytes: u64 = 0;

    for file in MODEL_FILES {
        let dest = dir.join(file.file_name);
        if tokio::fs::metadata(&dest)
            .await
            .map(|m| m.len() == file.size)
            .unwrap_or(false)
            && verify_file_sha256(&dest, file.sha256).await?
        {
            completed_bytes += file.size;
            download.lock().downloaded_bytes = completed_bytes;
            continue;
        }

        let url = format!("{MODEL_BASE_URL}{MODEL_REV}/{}", file.repo_path);
        let response = client
            .get(&url)
            .header(reqwest::header::USER_AGENT, "CR-BYOK")
            .send()
            .await?;
        if !response.status().is_success() {
            return Err(Error::Provider(format!(
                "download {} failed: HTTP {}",
                file.file_name,
                response.status()
            )));
        }

        let tmp = dir.join(format!(".{}.{}.tmp", file.file_name, uuid::Uuid::new_v4()));
        let mut out = tokio::fs::File::create(&tmp).await?;
        let mut hasher = Sha256::new();
        let mut file_bytes: u64 = 0;
        let mut stream = response.bytes_stream();
        while let Some(chunk) = stream.next().await {
            let chunk = chunk?;
            hasher.update(&chunk);
            tokio::io::AsyncWriteExt::write_all(&mut out, &chunk).await?;
            file_bytes += chunk.len() as u64;
            download.lock().downloaded_bytes = completed_bytes + file_bytes;
        }
        tokio::io::AsyncWriteExt::flush(&mut out).await?;
        drop(out);

        let actual_sha = hex::encode(hasher.finalize());
        if file_bytes != file.size || actual_sha != file.sha256 {
            let _ = tokio::fs::remove_file(&tmp).await;
            return Err(Error::Provider(format!(
                "{} checksum mismatch (expected {}, got {})",
                file.file_name, file.sha256, actual_sha
            )));
        }
        tokio::fs::rename(&tmp, &dest).await?;
        completed_bytes += file.size;
        download.lock().downloaded_bytes = completed_bytes;
    }

    Ok(())
}

async fn verify_file_sha256(path: &Path, expected: &str) -> Result<bool> {
    let path = path.to_path_buf();
    let expected = expected.to_owned();
    tokio::task::spawn_blocking(move || -> Result<bool> {
        let bytes = fs::read(path)?;
        Ok(hex::encode(Sha256::digest(&bytes)) == expected)
    })
    .await
    .map_err(|error| Error::Store(format!("sha256 verify task failed: {error}")))?
}

fn filter_model_spans(
    text: &str,
    raw: &[RawModelSpan],
    min_score: f64,
    cover_secrets: bool,
    cover_personal: bool,
) -> Vec<Span> {
    let mut out = Vec::new();
    for item in raw {
        if item.score < min_score || item.start >= item.end || item.end > text.len() {
            continue;
        }
        let (kind, is_secret) = match item.label {
            "common_secret" if cover_secrets => ("SECRET", true),
            "private_person" if cover_personal => ("PERSON", false),
            "private_address" if cover_personal => ("ADDRESS", false),
            "phone" if cover_personal => ("PHONE", false),
            "email" if cover_personal => ("EMAIL", false),
            "account" if cover_personal => ("ACCOUNT", false),
            "payment_card" if cover_personal => ("BANK_CARD", false),
            _ => continue,
        };
        if !text.is_char_boundary(item.start) || !text.is_char_boundary(item.end) {
            continue;
        }
        let mut start = item.start;
        let mut end = item.end;
        // Trim JSON key bleed-in (e.g. `secret":"value` -> `value`).
        if is_secret {
            if let Some(pos) = text[start..end].rfind("\":\"") {
                start += pos + 3;
            }
        }
        let trimmed = text[start..end].trim_matches(|c: char| {
            c.is_whitespace() || matches!(c, '"' | '\'' | ',' | ';' | ':' | '(' | ')' | '[' | ']')
        });
        if trimmed.chars().count() < 2 {
            continue;
        }
        let offset = trimmed.as_ptr() as usize - text.as_ptr() as usize;
        start = offset;
        end = offset + trimmed.len();
        if kind == "PERSON" && is_likely_code_identifier(trimmed) {
            continue;
        }
        out.push(Span {
            start,
            end,
            kind: kind.to_owned(),
            finder: Finder::Model,
            is_secret,
        });
    }
    out
}

fn is_likely_code_identifier(value: &str) -> bool {
    value.contains('_')
        || value.contains("::")
        || value.contains('.')
        || value.contains('/')
        || value.bytes().all(|b| b.is_ascii_lowercase())
}

// ============================================================================
// Pure-Rust ONNX initializer parser & 12-layer quantized MiniLM BERT inference
// ============================================================================

struct GuardModel {
    tokenizer: Tokenizer,
    net: BertNet,
}

impl GuardModel {
    fn load(dir: &Path) -> Result<Self> {
        let tokenizer = Tokenizer::from_file(dir.join("tokenizer.json"))
            .map_err(|error| Error::Config(format!("failed to load tokenizer.json: {error}")))?;
        let net = BertNet::load(&dir.join("model_int8.onnx"))?;
        Ok(Self { tokenizer, net })
    }

    fn find(&self, text: &str) -> Vec<RawModelSpan> {
        let Ok(encoding) = self.tokenizer.encode(text, false) else {
            return Vec::new();
        };
        let ids = encoding.get_ids();
        let offsets = encoding.get_offsets();
        let n = ids.len();
        if n == 0 {
            return Vec::new();
        }

        let mut starts = Vec::new();
        let mut start = 0;
        loop {
            starts.push(start);
            if start + WINDOW_TOKENS >= n {
                break;
            }
            start += WINDOW_TOKENS - WINDOW_OVERLAP;
        }

        let window_logits: Vec<Vec<f32>> = starts
            .par_iter()
            .map(|&win_start| {
                let win_end = (win_start + WINDOW_TOKENS).min(n);
                let mut seq = Vec::with_capacity(win_end - win_start + 2);
                seq.push(0usize); // <s>
                for &id in &ids[win_start..win_end] {
                    seq.push(id as usize);
                }
                seq.push(2usize); // </s>
                self.net.logits(&seq)
            })
            .collect();

        let num_labels = LABELS.len();
        let mut best_label = vec![0usize; n];
        let mut best_prob = vec![0.0f64; n];
        let mut best_margin = vec![-1isize; n];

        for (w_idx, &win_start) in starts.iter().enumerate() {
            let win_end = (win_start + WINDOW_TOKENS).min(n);
            let lg = &window_logits[w_idx];
            let len = win_end - win_start;
            for i in 0..len {
                let j = win_start + i;
                let margin = i.min(len - 1 - i) as isize;
                if margin <= best_margin[j] {
                    continue;
                }
                let row = &lg[(i + 1) * num_labels..(i + 2) * num_labels];
                let (mut best_c, mut mx) = (0usize, row[0]);
                for (c, &v) in row.iter().enumerate().skip(1) {
                    if v > mx {
                        best_c = c;
                        mx = v;
                    }
                }
                let sum: f64 = row.iter().map(|&v| f64::from(v - mx).exp()).sum();
                best_margin[j] = margin;
                best_label[j] = best_c;
                best_prob[j] = 1.0 / sum;
            }
        }

        decode_bio(offsets, &best_label, &best_prob)
    }
}

fn decode_bio(offsets: &[(usize, usize)], labels: &[usize], probs: &[f64]) -> Vec<RawModelSpan> {
    let mut spans: Vec<RawModelSpan> = Vec::new();
    let mut cur: Option<usize> = None;

    for (j, &(start, end)) in offsets.iter().enumerate() {
        if start == end {
            continue;
        }
        let tag = LABELS.get(labels[j]).copied().unwrap_or("O");
        if tag == "O" {
            cur = None;
            continue;
        }
        let label = &tag[2..];
        if tag.starts_with('B') || cur.is_none_or(|idx| spans[idx].label != label) {
            spans.push(RawModelSpan {
                start,
                end,
                label,
                score: probs[j],
            });
            cur = Some(spans.len() - 1);
        } else if let Some(idx) = cur {
            spans[idx].end = end;
            spans[idx].score = spans[idx].score.min(probs[j]);
        }
    }

    spans.retain(|s| s.score >= FLOOR_SCORE);
    spans
}

struct QMat {
    k: usize,
    n: usize,
    /// Column-major int8 weights `[n, k]` for cache-friendly contiguous dot products.
    w_col: Vec<i8>,
    scale: Vec<f32>,
    zp: Vec<i32>,
    col_sum: Vec<i32>,
}

impl QMat {
    fn from_row_major(k: usize, n: usize, raw: &[u8], scale: Vec<f32>, zp_raw: &[u8]) -> Self {
        let mut w_col = vec![0i8; n * k];
        let mut col_sum = vec![0i32; n];
        for r in 0..k {
            for c in 0..n {
                let v = raw[r * n + c] as i8;
                w_col[c * k + r] = v;
                col_sum[c] += i32::from(v);
            }
        }
        let zp = zp_raw.iter().map(|&b| i32::from(b as i8)).collect();
        Self {
            k,
            n,
            w_col,
            scale,
            zp,
            col_sum,
        }
    }

    fn matmul(&self, x: &[f32], rows: usize) -> Vec<f32> {
        let (q, xs, xz) = dynamic_quantize_linear(x);
        let mut s = vec![0i8; q.len()];
        let mut xsum = vec![0i32; rows];
        for r in 0..rows {
            let mut sum = 0i32;
            let row_q = &q[r * self.k..(r + 1) * self.k];
            let row_s = &mut s[r * self.k..(r + 1) * self.k];
            for i in 0..self.k {
                let v = i32::from(row_q[i]);
                sum += v;
                row_s[i] = (v - 128) as i8;
            }
            xsum[r] = sum;
        }

        let mut out = vec![0.0f32; rows * self.n];
        let k = self.k;
        out.par_chunks_mut(self.n)
            .enumerate()
            .for_each(|(r, out_row)| {
                let a = &s[r * k..(r + 1) * k];
                let xr = xsum[r];
                for (c, slot) in out_row.iter_mut().enumerate().take(self.n) {
                    let w = &self.w_col[c * k..(c + 1) * k];
                    let mut acc = 0i32;
                    for i in 0..k {
                        acc += i32::from(a[i]) * i32::from(w[i]);
                    }
                    let wz = self.zp[c];
                    let v = acc + 128 * self.col_sum[c] - wz * xr - xz * self.col_sum[c]
                        + (k as i32) * xz * wz;
                    *slot = (v as f32) * (xs * self.scale[c]);
                }
            });
        out
    }
}

struct BertLayer {
    qkv: QMat,
    qkv_bias: Vec<f32>,
    attn_out: QMat,
    attn_bias: Vec<f32>,
    ln1_w: Vec<f32>,
    ln1_b: Vec<f32>,
    up: QMat,
    up_bias: Vec<f32>,
    smooth: Vec<f32>,
    down: QMat,
    down_bias: Vec<f32>,
    ln2_w: Vec<f32>,
    ln2_b: Vec<f32>,
}

struct BertNet {
    word: Vec<u8>,
    word_scale: Vec<f32>,
    word_zp: Vec<i32>,
    vocab_size: usize,
    pos: Vec<f32>,
    typ: Vec<f32>,
    pos_ids: Vec<usize>,
    emb_ln_w: Vec<f32>,
    emb_ln_b: Vec<f32>,
    layers: Vec<BertLayer>,
    cls: QMat,
    cls_bias: Vec<f32>,
    num_labels: usize,
}

impl BertNet {
    fn load(onnx_path: &Path) -> Result<Self> {
        let tensors = read_onnx_initializers(onnx_path)?;
        let get = |name: &str| -> Result<&OnnxTensor> {
            tensors
                .get(name)
                .ok_or_else(|| Error::Config(format!("ONNX model missing tensor '{name}'")))
        };
        let fl = |name: &str, expected: usize| -> Result<Vec<f32>> {
            let t = get(name)?;
            let vals = t.as_f32()?;
            if vals.len() != expected {
                return Err(Error::Config(format!(
                    "tensor '{name}' len {} != {expected}",
                    vals.len()
                )));
            }
            Ok(vals)
        };
        let emb_dequant = |prefix: &str| -> Result<Vec<f32>> {
            let q = get(&format!("{prefix}.weight_quantized"))?;
            let sc = get(&format!("{prefix}.weight_scale"))?.as_f32()?;
            let zp = get(&format!("{prefix}.weight_zero_point"))?;
            let mut out = Vec::with_capacity(q.raw.len());
            for (i, &b) in q.raw.iter().enumerate() {
                let c = i % HIDDEN;
                out.push(((i32::from(b) - i32::from(zp.raw[c])) as f32) * sc[c]);
            }
            Ok(out)
        };
        let load_qmat = |prefix: &str, k: usize| -> Result<QMat> {
            let q = get(&format!("{prefix}_quantized"))?;
            if q.dims.len() != 2 || q.dims[0] as usize != k {
                return Err(Error::Config(format!(
                    "tensor '{prefix}_quantized' unexpected shape {:?}",
                    q.dims
                )));
            }
            let n = q.dims[1] as usize;
            let sc = get(&format!("{prefix}_scale"))?.as_f32()?;
            let zp = get(&format!("{prefix}_zero_point"))?;
            Ok(QMat::from_row_major(k, n, &q.raw, sc, &zp.raw))
        };

        let word_q = get("inner.bert.embeddings.word_embeddings.weight_quantized")?;
        let vocab_size = *word_q.dims.first().unwrap_or(&0) as usize;
        let word_scale = get("inner.bert.embeddings.word_embeddings.weight_scale")?.as_f32()?;
        let word_zp: Vec<i32> = get("inner.bert.embeddings.word_embeddings.weight_zero_point")?
            .raw
            .iter()
            .map(|&b| i32::from(b))
            .collect();
        let pos = emb_dequant("inner.bert.embeddings.position_embeddings")?;
        let typ = emb_dequant("inner.bert.embeddings.token_type_embeddings")?;
        let pos_ids: Vec<usize> = get("onnx::Slice_206")?
            .as_i64()?
            .into_iter()
            .map(|v| v as usize)
            .collect();
        let emb_ln_w = fl("inner.bert.embeddings.LayerNorm.weight", HIDDEN)?;
        let emb_ln_b = fl("inner.bert.embeddings.LayerNorm.bias", HIDDEN)?;

        let mut layers = Vec::with_capacity(LAYERS);
        for i in 0..LAYERS {
            let p = format!("inner.bert.encoder.layer.{i}.");
            let m = 1299 + 16 * i;
            layers.push(BertLayer {
                qkv: load_qmat(&format!("Attention_{i}_qkv_weight"), HIDDEN)?,
                qkv_bias: fl(&format!("Attention_{i}_qkv_bias"), 3 * HIDDEN)?,
                attn_out: load_qmat(&format!("onnx::MatMul_{m}"), HIDDEN)?,
                attn_bias: fl(&format!("{p}attention.output.dense.bias"), HIDDEN)?,
                ln1_w: fl(&format!("{p}attention.output.LayerNorm.weight"), HIDDEN)?,
                ln1_b: fl(&format!("{p}attention.output.LayerNorm.bias"), HIDDEN)?,
                up: load_qmat(&format!("onnx::MatMul_{}", m + 1), HIDDEN)?,
                up_bias: fl(&format!("{p}intermediate.dense.bias"), INTER)?,
                smooth: fl(&format!("r15_smooth_inv_s_{i}"), INTER)?,
                down: load_qmat(&format!("onnx::MatMul_{}", m + 2), INTER)?,
                down_bias: fl(&format!("{p}output.dense.bias"), HIDDEN)?,
                ln2_w: fl(&format!("{p}output.LayerNorm.weight"), HIDDEN)?,
                ln2_b: fl(&format!("{p}output.LayerNorm.bias"), HIDDEN)?,
            });
        }

        let cls = load_qmat("onnx::MatMul_1478", HIDDEN)?;
        let num_labels = cls.n;
        let cls_bias = fl("inner.classifier.bias", num_labels)?;

        Ok(Self {
            word: word_q.raw.clone(),
            word_scale,
            word_zp,
            vocab_size,
            pos,
            typ,
            pos_ids,
            emb_ln_w,
            emb_ln_b,
            layers,
            cls,
            cls_bias,
            num_labels,
        })
    }

    fn logits(&self, ids: &[usize]) -> Vec<f32> {
        let n = ids.len().min(MAX_POS);
        let mut x = vec![0.0f32; n * HIDDEN];
        for (t, &id) in ids.iter().take(n).enumerate() {
            let safe_id = id.min(self.vocab_size.saturating_sub(1));
            let w = &self.word[safe_id * HIDDEN..(safe_id + 1) * HIDDEN];
            let pos_idx = self.pos_ids.get(t).copied().unwrap_or(t);
            let p = &self.pos[pos_idx * HIDDEN..(pos_idx + 1) * HIDDEN];
            let row = &mut x[t * HIDDEN..(t + 1) * HIDDEN];
            for i in 0..HIDDEN {
                let we = ((i32::from(w[i]) - self.word_zp[i]) as f32) * self.word_scale[i];
                row[i] = (we + self.typ[i]) + p[i];
            }
        }
        layer_norm(&mut x, n, &self.emb_ln_w, &self.emb_ln_b);

        for layer in &self.layers {
            let mut qkv = layer.qkv.matmul(&x, n);
            for t in 0..n {
                let row = &mut qkv[t * 3 * HIDDEN..(t + 1) * 3 * HIDDEN];
                for (val, &bias) in row.iter_mut().zip(&layer.qkv_bias) {
                    *val += bias;
                }
            }
            let ctx = self_attention(&qkv, n);
            let mut a = layer.attn_out.matmul(&ctx, n);
            skip_layer_norm(&mut a, &x, n, &layer.attn_bias, &layer.ln1_w, &layer.ln1_b);
            x = a;

            let mut h = layer.up.matmul(&x, n);
            for t in 0..n {
                let row = &mut h[t * INTER..(t + 1) * INTER];
                for ((val, &bias), &smooth) in row.iter_mut().zip(&layer.up_bias).zip(&layer.smooth)
                {
                    *val = gelu(*val + bias) * smooth;
                }
            }
            let mut o = layer.down.matmul(&h, n);
            skip_layer_norm(&mut o, &x, n, &layer.down_bias, &layer.ln2_w, &layer.ln2_b);
            x = o;
        }

        let mut out = self.cls.matmul(&x, n);
        for t in 0..n {
            let row = &mut out[t * self.num_labels..(t + 1) * self.num_labels];
            for (val, &bias) in row.iter_mut().zip(&self.cls_bias) {
                *val += bias;
            }
        }
        out
    }
}

fn dynamic_quantize_linear(x: &[f32]) -> (Vec<u8>, f32, i32) {
    let mut lo = 0.0f32;
    let mut hi = 0.0f32;
    for &v in x {
        if v < lo {
            lo = v;
        }
        if v > hi {
            hi = v;
        }
    }
    let scale = if hi != lo { (hi - lo) / 255.0 } else { 1.0 };
    let z = ((0.0 - lo) / scale).clamp(0.0, 255.0);
    let zp = round_to_even(f64::from(z));
    let q = x
        .iter()
        .map(|&v| (round_to_even(f64::from(v / scale)) + zp).clamp(0, 255) as u8)
        .collect();
    (q, scale, zp)
}

fn round_to_even(v: f64) -> i32 {
    v.round_ties_even() as i32
}

fn layer_norm(x: &mut [f32], rows: usize, w: &[f32], b: &[f32]) {
    for r in 0..rows {
        let row = &mut x[r * HIDDEN..(r + 1) * HIDDEN];
        let mean = row.iter().copied().sum::<f32>() / (HIDDEN as f32);
        let var = row
            .iter()
            .map(|&v| {
                let d = v - mean;
                d * d
            })
            .sum::<f32>()
            / (HIDDEN as f32);
        let inv = (1.0 / (f64::from(var) + 1e-12).sqrt()) as f32;
        for i in 0..HIDDEN {
            row[i] = (row[i] - mean) * inv * w[i] + b[i];
        }
    }
}

fn skip_layer_norm(out: &mut [f32], skip: &[f32], rows: usize, bias: &[f32], w: &[f32], b: &[f32]) {
    for r in 0..rows {
        let o = &mut out[r * HIDDEN..(r + 1) * HIDDEN];
        let s = &skip[r * HIDDEN..(r + 1) * HIDDEN];
        for i in 0..HIDDEN {
            o[i] = o[i] + s[i] + bias[i];
        }
    }
    layer_norm(out, rows, w, b);
}

fn self_attention(qkv: &[f32], n: usize) -> Vec<f32> {
    const D: usize = HIDDEN / HEADS;
    let scale = 1.0 / (D as f32).sqrt();
    let mut ctx = vec![0.0f32; n * HIDDEN];

    for h in 0..HEADS {
        let h_off = h * D;
        for t in 0..n {
            let q_row = &qkv[t * 3 * HIDDEN + h_off..t * 3 * HIDDEN + h_off + D];
            let mut scores = vec![0.0f32; n];
            let mut mx = f32::NEG_INFINITY;
            for u in 0..n {
                let k_row =
                    &qkv[u * 3 * HIDDEN + HIDDEN + h_off..u * 3 * HIDDEN + HIDDEN + h_off + D];
                let mut dot = 0.0f32;
                for i in 0..D {
                    dot += q_row[i] * k_row[i];
                }
                let s = dot * scale;
                scores[u] = s;
                if s > mx {
                    mx = s;
                }
            }
            let mut sum = 0.0f32;
            for s in &mut scores {
                *s = (*s - mx).exp();
                sum += *s;
            }
            let inv = 1.0 / sum;
            let out_slice = &mut ctx[t * HIDDEN + h_off..t * HIDDEN + h_off + D];
            for u in 0..n {
                let p = scores[u] * inv;
                let v_row = &qkv
                    [u * 3 * HIDDEN + 2 * HIDDEN + h_off..u * 3 * HIDDEN + 2 * HIDDEN + h_off + D];
                for i in 0..D {
                    out_slice[i] += p * v_row[i];
                }
            }
        }
    }
    ctx
}

/// Exact `x * Phi(x)` using Abramowitz & Stegun 7.1.26 `erf` approximation (< 1.5e-7 error).
#[allow(clippy::excessive_precision)]
fn gelu(x: f32) -> f32 {
    let z = x * std::f32::consts::FRAC_1_SQRT_2;
    let sign = if z < 0.0 { -1.0 } else { 1.0 };
    let a = z.abs();
    let t = 1.0 / (1.0 + 0.3275911 * a);
    let poly = (((((1.061405429 * t - 1.453152027) * t) + 1.421413741) * t - 0.284496736) * t
        + 0.254829592)
        * t;
    let erf = sign * (1.0 - poly * (-a * a).exp());
    0.5 * x * (1.0 + erf)
}

// ============================================================================
// Minimal ONNX protobuf initializer reader (no schema codegen needed)
// ============================================================================

struct OnnxTensor {
    dims: Vec<i64>,
    dtype: i32,
    raw: Vec<u8>,
}

impl OnnxTensor {
    fn as_f32(&self) -> Result<Vec<f32>> {
        if self.dtype != 1 || !self.raw.len().is_multiple_of(4) {
            return Err(Error::Config("expected float32 ONNX tensor".into()));
        }
        Ok(self
            .raw
            .as_chunks::<4>()
            .0
            .iter()
            .map(|&c| f32::from_le_bytes(c))
            .collect())
    }

    fn as_i64(&self) -> Result<Vec<i64>> {
        if self.dtype != 7 || !self.raw.len().is_multiple_of(8) {
            return Err(Error::Config("expected int64 ONNX tensor".into()));
        }
        Ok(self
            .raw
            .as_chunks::<8>()
            .0
            .iter()
            .map(|&c| i64::from_le_bytes(c))
            .collect())
    }
}

fn read_onnx_initializers(path: &Path) -> Result<HashMap<String, OnnxTensor>> {
    let bytes = fs::read(path)?;
    let mut graph_slice: Option<&[u8]> = None;
    parse_proto_fields(&bytes, |num, wire, _val, data| {
        if num == 7 && wire == 2 {
            graph_slice = Some(data);
        }
        Ok(())
    })?;
    let graph = graph_slice.ok_or_else(|| Error::Config("ONNX file missing graph".into()))?;
    let dir = path.parent().unwrap_or_else(|| Path::new("."));
    let mut ext_cache: HashMap<String, Vec<u8>> = HashMap::new();
    let mut out = HashMap::new();

    parse_proto_fields(graph, |num, wire, _val, data| {
        if num == 5 && wire == 2 {
            let (name, tensor) = parse_tensor_proto(data, dir, &mut ext_cache)?;
            out.insert(name, tensor);
        }
        Ok(())
    })?;
    Ok(out)
}

fn parse_tensor_proto(
    bytes: &[u8],
    dir: &Path,
    ext_cache: &mut HashMap<String, Vec<u8>>,
) -> Result<(String, OnnxTensor)> {
    let mut dims = Vec::new();
    let mut dtype = 0i32;
    let mut name = String::new();
    let mut raw: Option<Vec<u8>> = None;
    let mut floats = Vec::new();
    let mut ints = Vec::new();
    let mut external = false;
    let mut location = String::new();
    let mut offset: usize = 0;
    let mut length: Option<usize> = None;

    parse_proto_fields(bytes, |num, wire, val, data| {
        match num {
            1 => {
                if wire == 2 {
                    parse_packed_varints(data, |x| dims.push(x as i64))?;
                } else {
                    dims.push(val as i64);
                }
            }
            2 => dtype = val as i32,
            4 => {
                if wire == 2 {
                    for &chunk in data.as_chunks::<4>().0 {
                        floats.push(f32::from_le_bytes(chunk));
                    }
                } else if wire == 5 {
                    floats.push(f32::from_bits(val as u32));
                }
            }
            5 | 7 => {
                if wire == 2 {
                    parse_packed_varints(data, |x| ints.push(x as i64))?;
                } else {
                    ints.push(val as i64);
                }
            }
            8 => name = String::from_utf8_lossy(data).into_owned(),
            9 => raw = Some(data.to_vec()),
            13 => {
                let mut k = String::new();
                let mut v = String::new();
                parse_proto_fields(data, |n, _, _, d| {
                    if n == 1 {
                        k = String::from_utf8_lossy(d).into_owned();
                    } else if n == 2 {
                        v = String::from_utf8_lossy(d).into_owned();
                    }
                    Ok(())
                })?;
                match k.as_str() {
                    "location" => location = v,
                    "offset" => offset = v.parse().unwrap_or(0),
                    "length" => length = v.parse().ok(),
                    _ => {}
                }
            }
            14 => external = val == 1,
            _ => {}
        }
        Ok(())
    })?;

    let elem_size: usize = match dtype {
        1 => 4,     // float32
        2 | 3 => 1, // uint8 / int8
        6 => 4,     // int32
        7 => 8,     // int64
        _ => {
            return Err(Error::Config(format!(
                "unsupported ONNX dtype {dtype} in '{name}'"
            )));
        }
    };
    let elem_count: usize = dims.iter().map(|&d| d.max(0) as usize).product();
    let final_raw = if external {
        let base = Path::new(&location)
            .file_name()
            .and_then(|s| s.to_str())
            .unwrap_or("");
        if base != location || base.is_empty() {
            return Err(Error::Config(format!(
                "invalid ONNX external data path '{location}'"
            )));
        }
        if !ext_cache.contains_key(base) {
            ext_cache.insert(base.to_owned(), fs::read(dir.join(base))?);
        }
        let ext = &ext_cache[base];
        let len = length.unwrap_or(elem_count * elem_size);
        if offset.saturating_add(len) > ext.len() {
            return Err(Error::Config(format!(
                "ONNX external data out of bounds for '{name}'"
            )));
        }
        ext[offset..offset + len].to_vec()
    } else if let Some(raw) = raw {
        raw
    } else if !floats.is_empty() {
        let mut buf = Vec::with_capacity(floats.len() * 4);
        for f in floats {
            buf.extend_from_slice(&f.to_le_bytes());
        }
        buf
    } else if !ints.is_empty() {
        let mut buf = Vec::with_capacity(ints.len() * elem_size);
        for x in ints {
            match elem_size {
                1 => buf.push(x as u8),
                4 => buf.extend_from_slice(&(x as i32).to_le_bytes()),
                8 => buf.extend_from_slice(&x.to_le_bytes()),
                _ => {}
            }
        }
        buf
    } else {
        Vec::new()
    };

    Ok((
        name,
        OnnxTensor {
            dims,
            dtype,
            raw: final_raw,
        },
    ))
}

fn read_varint(bytes: &[u8], pos: &mut usize) -> Result<u64> {
    let mut val = 0u64;
    let mut shift = 0u32;
    while *pos < bytes.len() && shift < 64 {
        let b = bytes[*pos];
        *pos += 1;
        val |= u64::from(b & 0x7f) << shift;
        if b & 0x80 == 0 {
            return Ok(val);
        }
        shift += 7;
    }
    Err(Error::Config("truncated protobuf varint".into()))
}

fn parse_packed_varints(bytes: &[u8], mut f: impl FnMut(u64)) -> Result<()> {
    let mut pos = 0;
    while pos < bytes.len() {
        f(read_varint(bytes, &mut pos)?);
    }
    Ok(())
}

fn parse_proto_fields<'a>(
    bytes: &'a [u8],
    mut f: impl FnMut(u32, u8, u64, &'a [u8]) -> Result<()>,
) -> Result<()> {
    let mut pos = 0;
    while pos < bytes.len() {
        let tag = read_varint(bytes, &mut pos)?;
        let num = (tag >> 3) as u32;
        let wire = (tag & 0x7) as u8;
        match wire {
            0 => {
                let v = read_varint(bytes, &mut pos)?;
                f(num, wire, v, &[])?;
            }
            1 => {
                if pos + 8 > bytes.len() {
                    return Err(Error::Config("truncated protobuf fixed64".into()));
                }
                let v = u64::from_le_bytes(bytes[pos..pos + 8].try_into().unwrap());
                pos += 8;
                f(num, wire, v, &[])?;
            }
            2 => {
                let len = read_varint(bytes, &mut pos)? as usize;
                if pos + len > bytes.len() {
                    return Err(Error::Config("truncated protobuf length-delimited".into()));
                }
                let slice = &bytes[pos..pos + len];
                pos += len;
                f(num, wire, 0, slice)?;
            }
            5 => {
                if pos + 4 > bytes.len() {
                    return Err(Error::Config("truncated protobuf fixed32".into()));
                }
                let v = u64::from(u32::from_le_bytes(bytes[pos..pos + 4].try_into().unwrap()));
                pos += 4;
                f(num, wire, v, &[])?;
            }
            _ => {
                return Err(Error::Config(format!("unsupported protobuf wire {wire}")));
            }
        }
    }
    Ok(())
}
