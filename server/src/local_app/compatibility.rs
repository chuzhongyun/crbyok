//! Detects the installed Cursor version and classifies its protocol compatibility.
//!
//! Compatibility bounds start from the compile-time `protocols/cursor/compatibility.json`
//! (or a matching on-disk cache from a previous fetch) and refresh through a URL in the
//! GitHub-hosted `compatibility-source.json` using the shared `NetworkClients`.
use std::{
    env, fs,
    path::{Path, PathBuf},
    sync::{Arc, OnceLock},
    time::{Duration, Instant},
};

use parking_lot::Mutex;
use serde::{Deserialize, Serialize};
use tokio::sync::watch;

use crate::{config, network::NetworkClients};

const COMPATIBILITY_JSON: &str = include_str!("../../../protocols/cursor/compatibility.json");
const REMOTE_COMPATIBILITY_SOURCE_URL: &str =
    "https://raw.githubusercontent.com/chuzhongyun/crbyok/main/protocols/cursor/compatibility-source.json";
const CACHE_FILE_NAME: &str = "cursor-compatibility.json";
const REFRESH_TTL: Duration = Duration::from_secs(5 * 60);
const RETRY_BACKOFF: Duration = Duration::from_secs(60);
const FETCH_TIMEOUT: Duration = Duration::from_secs(5);
const MAX_RESPONSE_BYTES: usize = 64 * 1024;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize, serde::Serialize)]
#[serde(rename_all = "snake_case")]
pub enum CursorCompatibility {
    InRange,
    Older,
    Newer,
    Unknown,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct CompatibilityBounds {
    pub(super) min: [u32; 3],
    pub(super) max: [u32; 3],
}

impl CompatibilityBounds {
    pub(super) fn min_string(self) -> String {
        format!("{}.{}.{}", self.min[0], self.min[1], self.min[2])
    }

    pub(super) fn max_string(self) -> String {
        format!("{}.{}.{}", self.max[0], self.max[1], self.max[2])
    }
}

#[derive(Deserialize)]
struct PackageVersion {
    version: String,
}

#[derive(Deserialize)]
struct CompatibilityFile {
    min_version: String,
    max_version: String,
}

#[derive(Deserialize)]
struct CompatibilitySource {
    url: String,
}

#[derive(Deserialize, Serialize)]
struct CachedCompatibilityFile {
    embedded_min: [u32; 3],
    embedded_max: [u32; 3],
    min_version: String,
    max_version: String,
}

fn embedded_bounds() -> CompatibilityBounds {
    static BOUNDS: OnceLock<CompatibilityBounds> = OnceLock::new();
    *BOUNDS.get_or_init(|| {
        let parsed: CompatibilityFile = serde_json::from_str(COMPATIBILITY_JSON)
            .expect("protocols/cursor/compatibility.json must be valid JSON");
        let min = version_key(&parsed.min_version)
            .expect("protocols/cursor/compatibility.json min_version must be semver");
        let max = version_key(&parsed.max_version)
            .expect("protocols/cursor/compatibility.json max_version must be semver");
        assert!(
            min <= max,
            "protocols/cursor/compatibility.json min_version must not exceed max_version"
        );
        CompatibilityBounds { min, max }
    })
}

/// Shared compatibility-bounds cache owned by the local Cursor harness.
///
/// Serves immediate reads from memory (seeded from disk cache or compile-time
/// defaults) and performs single-flight refreshes from GitHub on status reads.
#[derive(Clone)]
pub(super) struct CompatibilityCache {
    endpoint: Arc<str>,
    cache_path: Option<PathBuf>,
    refresh_ttl: Duration,
    retry_backoff: Duration,
    fetch_timeout: Duration,
    inner: Arc<CacheInner>,
}

struct CacheInner {
    state: Mutex<CacheState>,
    generation: watch::Sender<u64>,
}

struct CacheState {
    bounds: CompatibilityBounds,
    last_success: Option<Instant>,
    last_attempt: Option<Instant>,
    refreshing: bool,
}

struct RefreshGuard {
    inner: Arc<CacheInner>,
    armed: bool,
}

impl RefreshGuard {
    fn new(inner: Arc<CacheInner>) -> Self {
        Self { inner, armed: true }
    }

    fn finish(mut self, outcome: Option<CompatibilityBounds>) {
        self.armed = false;
        let now = Instant::now();
        {
            let mut state = self.inner.state.lock();
            if let Some(bounds) = outcome {
                state.bounds = bounds;
                state.last_success = Some(now);
            }
            state.last_attempt = Some(now);
            state.refreshing = false;
        }
        self.inner
            .generation
            .send_modify(|generation| *generation += 1);
    }
}

impl Drop for RefreshGuard {
    fn drop(&mut self) {
        if !self.armed {
            return;
        }
        {
            let mut state = self.inner.state.lock();
            state.last_attempt = Some(Instant::now());
            state.refreshing = false;
        }
        self.inner
            .generation
            .send_modify(|generation| *generation += 1);
    }
}

impl CompatibilityCache {
    pub(super) fn managed() -> Self {
        let cache_path = config::cache_dir()
            .ok()
            .map(|dir| dir.join(CACHE_FILE_NAME));
        Self::with_config(
            REMOTE_COMPATIBILITY_SOURCE_URL,
            cache_path,
            REFRESH_TTL,
            RETRY_BACKOFF,
            FETCH_TIMEOUT,
        )
    }

    fn with_config(
        endpoint: impl Into<Arc<str>>,
        cache_path: Option<PathBuf>,
        refresh_ttl: Duration,
        retry_backoff: Duration,
        fetch_timeout: Duration,
    ) -> Self {
        let embedded = embedded_bounds();
        let initial_bounds = cache_path
            .as_deref()
            .and_then(|path| load_disk_cache(path, embedded))
            .unwrap_or(embedded);
        let (generation, _) = watch::channel(0u64);
        Self {
            endpoint: endpoint.into(),
            cache_path,
            refresh_ttl,
            retry_backoff,
            fetch_timeout,
            inner: Arc::new(CacheInner {
                state: Mutex::new(CacheState {
                    bounds: initial_bounds,
                    last_success: None,
                    last_attempt: None,
                    refreshing: false,
                }),
                generation,
            }),
        }
    }

    pub(super) fn current_bounds(&self) -> CompatibilityBounds {
        self.inner.state.lock().bounds
    }

    pub(super) fn invalidate(&self) {
        let mut state = self.inner.state.lock();
        state.last_success = None;
        state.last_attempt = None;
    }

    pub(super) async fn refresh_if_stale(&self, clients: &NetworkClients, force: bool) {
        let (should_spawn, mut rx) = {
            let mut state = self.inner.state.lock();
            if !force {
                if state
                    .last_success
                    .is_some_and(|last| last.elapsed() < self.refresh_ttl)
                {
                    return;
                }
                if !state.refreshing
                    && state
                        .last_attempt
                        .is_some_and(|last| last.elapsed() < self.retry_backoff)
                {
                    return;
                }
            }
            let rx = self.inner.generation.subscribe();
            let should_spawn = !state.refreshing;
            if should_spawn {
                state.refreshing = true;
            }
            (should_spawn, rx)
        };

        if should_spawn {
            let clients = clients.clone();
            let source_url = self.endpoint.clone();
            let cache_path = self.cache_path.clone();
            let fetch_timeout = self.fetch_timeout;
            let inner = self.inner.clone();
            tokio::spawn(async move {
                let guard = RefreshGuard::new(inner);
                let client = match clients.default_client().await {
                    Ok(client) => client,
                    Err(error) => {
                        tracing::debug!(
                            %error,
                            "failed to construct HTTP client for Cursor compatibility check"
                        );
                        guard.finish(None);
                        return;
                    }
                };
                match fetch_remote_bounds(&client, &source_url, fetch_timeout, force).await {
                    Ok((bounds, raw)) => {
                        if let Some(path) = cache_path {
                            let embedded = embedded_bounds();
                            let _ = tokio::task::spawn_blocking(move || {
                                if let Err(error) = save_disk_cache(&path, embedded, &raw) {
                                    tracing::debug!(
                                        %error,
                                        path = %path.display(),
                                        "failed to persist Cursor compatibility cache"
                                    );
                                }
                            })
                            .await;
                        }
                        guard.finish(Some(bounds));
                    }
                    Err(error) => {
                        tracing::debug!(
                            %error,
                            source_url = %source_url,
                            "failed to refresh Cursor compatibility bounds from GitHub; using cached fallback"
                        );
                        guard.finish(None);
                    }
                }
            });
        }

        // Status reads always have embedded or cached bounds. Only an
        // explicit recheck may put network latency on the request path.
        if force {
            let _ = tokio::time::timeout(self.fetch_timeout, rx.changed()).await;
        }
    }
}

async fn fetch_remote_bounds(
    client: &reqwest::Client,
    source_url: &str,
    timeout: Duration,
    force: bool,
) -> std::result::Result<(CompatibilityBounds, CompatibilityFile), String> {
    let source_bytes =
        fetch_remote_json(client, source_url, timeout, force, "compatibility source").await?;
    let source: CompatibilitySource = serde_json::from_slice(&source_bytes)
        .map_err(|error| format!("invalid compatibility source JSON: {error}"))?;
    let endpoint = reqwest::Url::parse(source.url.trim())
        .map_err(|error| format!("invalid compatibility URL: {error}"))?;
    if !matches!(endpoint.scheme(), "http" | "https")
        || !endpoint.username().is_empty()
        || endpoint.password().is_some()
    {
        return Err("compatibility URL must use HTTP(S) and contain no credentials".into());
    }
    let body =
        fetch_remote_json(client, endpoint.as_str(), timeout, force, "compatibility").await?;
    parse_remote_bounds(&body)
}

async fn fetch_remote_json(
    client: &reqwest::Client,
    endpoint: &str,
    timeout: Duration,
    force: bool,
    label: &str,
) -> std::result::Result<Vec<u8>, String> {
    let mut request = client
        .get(endpoint)
        .header(reqwest::header::ACCEPT, "application/json")
        .header(reqwest::header::USER_AGENT, "CR-BYOK")
        .timeout(timeout);
    if force {
        request = request.header(reqwest::header::CACHE_CONTROL, "no-cache");
    }
    let mut response = request.send().await.map_err(|error| error.to_string())?;
    let status = response.status();
    if !status.is_success() {
        return Err(format!("HTTP {status}"));
    }
    if response
        .content_length()
        .is_some_and(|length| length > MAX_RESPONSE_BYTES as u64)
    {
        return Err(format!("{label} response exceeds 64 KiB"));
    }
    let mut body = Vec::new();
    while let Some(chunk) = response.chunk().await.map_err(|error| error.to_string())? {
        if body.len().saturating_add(chunk.len()) > MAX_RESPONSE_BYTES {
            return Err(format!("{label} response exceeds 64 KiB"));
        }
        body.extend_from_slice(&chunk);
    }
    Ok(body)
}

fn parse_remote_bounds(
    bytes: &[u8],
) -> std::result::Result<(CompatibilityBounds, CompatibilityFile), String> {
    let parsed: CompatibilityFile =
        serde_json::from_slice(bytes).map_err(|error| format!("invalid JSON: {error}"))?;
    let min = version_key(&parsed.min_version)
        .ok_or_else(|| format!("invalid min_version '{}'", parsed.min_version))?;
    let max = version_key(&parsed.max_version)
        .ok_or_else(|| format!("invalid max_version '{}'", parsed.max_version))?;
    if min > max {
        return Err(format!(
            "min_version '{}' exceeds max_version '{}'",
            parsed.min_version, parsed.max_version
        ));
    }
    Ok((CompatibilityBounds { min, max }, parsed))
}

fn load_disk_cache(path: &Path, embedded: CompatibilityBounds) -> Option<CompatibilityBounds> {
    let bytes = fs::read(path).ok()?;
    let cached: CachedCompatibilityFile = serde_json::from_slice(&bytes).ok()?;
    if cached.embedded_min != embedded.min || cached.embedded_max != embedded.max {
        return None;
    }
    let min = version_key(&cached.min_version)?;
    let max = version_key(&cached.max_version)?;
    (min <= max).then_some(CompatibilityBounds { min, max })
}

fn save_disk_cache(
    path: &Path,
    embedded: CompatibilityBounds,
    remote: &CompatibilityFile,
) -> std::io::Result<()> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)?;
    }
    let payload = CachedCompatibilityFile {
        embedded_min: embedded.min,
        embedded_max: embedded.max,
        min_version: remote.min_version.clone(),
        max_version: remote.max_version.clone(),
    };
    let bytes = serde_json::to_vec(&payload)
        .map_err(|error| std::io::Error::new(std::io::ErrorKind::InvalidData, error))?;
    let temp = path.with_extension(format!("json.{}.tmp", uuid::Uuid::new_v4()));
    fs::write(&temp, bytes)?;
    if let Err(error) = fs::rename(&temp, path) {
        let _ = fs::remove_file(&temp);
        return Err(error);
    }
    Ok(())
}

#[cfg(windows)]
static LAUNCH_PACKAGE: Mutex<Option<PathBuf>> = Mutex::new(None);

#[cfg(windows)]
pub(super) fn remember_executable(path: &Path) {
    // User Setup can be installed outside LOCALAPPDATA. Keep only the path
    // selected for this process, so an upgrade is read from disk.
    *LAUNCH_PACKAGE.lock() = path.parent().map(|p| p.join("resources/app/package.json"));
}

pub fn detect_version() -> Option<String> {
    package_paths()
        .into_iter()
        .find_map(|path| read_version(&path))
}

pub(super) fn cursor_app_dirs() -> Vec<PathBuf> {
    package_paths()
        .into_iter()
        .filter_map(|path| path.parent().map(Path::to_path_buf))
        .collect()
}

pub(super) fn detect_with_bounds(
    bounds: CompatibilityBounds,
) -> (Option<String>, CursorCompatibility) {
    let Some(version) = detect_version() else {
        return (None, CursorCompatibility::Unknown);
    };
    let status = classify_with_bounds(&version, bounds);
    (Some(version), status)
}

fn classify_with_bounds(version: &str, bounds: CompatibilityBounds) -> CursorCompatibility {
    match version_key(version) {
        Some(key) if key < bounds.min => CursorCompatibility::Older,
        Some(key) if key > bounds.max => CursorCompatibility::Newer,
        Some(_) => CursorCompatibility::InRange,
        None => CursorCompatibility::Unknown,
    }
}

fn read_version(path: &PathBuf) -> Option<String> {
    let package: PackageVersion = serde_json::from_slice(&fs::read(path).ok()?).ok()?;
    (!package.version.is_empty()).then_some(package.version)
}

pub(super) fn installed_needs_http1() -> bool {
    needs_http1(detect_version().as_deref())
}

/// Only the affected legacy clients need the pre-beta.3 SSE configuration.
/// The advertised support range is independent of transport selection.
pub(crate) fn needs_http1(version: Option<&str>) -> bool {
    version
        .and_then(|v| version_key(v.split_whitespace().next()?))
        .is_some_and(|v| v < [3, 28, 0])
}

#[test]
fn http1_compatibility_is_scoped_to_old_clients() {
    for v in ["3.27.14", "3.27.14 (user setup)", "3.27.99-beta.1"] {
        assert!(needs_http1(Some(v)));
    }
    for v in [None, Some("unknown"), Some("3.28.0"), Some("3.36.13")] {
        assert!(!needs_http1(v));
    }
}

fn version_key(version: &str) -> Option<[u32; 3]> {
    let mut parts = version.split('.');
    let major = parts.next()?.parse().ok()?;
    let minor = parts.next()?.parse().ok()?;
    let patch = parts.next()?.split(['-', '+']).next()?.parse().ok()?;
    Some([major, minor, patch])
}

fn package_paths() -> Vec<PathBuf> {
    let mut paths = Vec::new();
    let home = dirs::home_dir();
    match env::consts::OS {
        "macos" => {
            for app_name in ["Grok Build.app", "Cursor.app"] {
                paths.push(
                    PathBuf::from("/Applications")
                        .join(app_name)
                        .join("Contents/Resources/app/package.json"),
                );
                if let Some(home) = home.as_ref() {
                    paths.push(
                        home.join("Applications")
                            .join(app_name)
                            .join("Contents/Resources/app/package.json"),
                    );
                }
            }
        }
        "windows" => {
            #[cfg(windows)]
            if let Some(path) = LAUNCH_PACKAGE.lock().clone() {
                paths.push(path);
            }
            if let Some(local) = env::var_os("LOCALAPPDATA") {
                paths
                    .push(PathBuf::from(&local).join("Programs/Cursor/resources/app/package.json"));
                paths.push(
                    PathBuf::from(local).join("Programs/Grok Build/resources/app/package.json"),
                );
            }
            if let Some(program_files) = env::var_os("PROGRAMFILES") {
                paths.push(PathBuf::from(&program_files).join("Cursor/resources/app/package.json"));
                paths.push(
                    PathBuf::from(program_files).join("Grok Build/resources/app/package.json"),
                );
            }
        }
        "linux" => {
            #[cfg(target_os = "linux")]
            paths.extend(linux_running_package_paths());
            paths.extend(linux_static_package_paths(home.as_deref()));
        }
        _ => {}
    }
    paths
}

fn linux_static_package_paths(home: Option<&Path>) -> Vec<PathBuf> {
    let mut paths = vec![
        PathBuf::from("/usr/share/grok-build/resources/app/package.json"),
        PathBuf::from("/usr/lib/grok-build/resources/app/package.json"),
        PathBuf::from("/opt/Grok Build/resources/app/package.json"),
        PathBuf::from("/opt/grok-build/resources/app/package.json"),
        PathBuf::from("/usr/share/cursor/resources/app/package.json"),
        PathBuf::from("/usr/lib/cursor/resources/app/package.json"),
        PathBuf::from("/opt/Cursor/resources/app/package.json"),
        PathBuf::from("/opt/cursor/resources/app/package.json"),
        PathBuf::from("/snap/cursor/current/usr/share/cursor/resources/app/package.json"),
        PathBuf::from("/var/lib/flatpak/app/com.cursor.Cursor/current/active/files/share/cursor/resources/app/package.json"),
    ];
    if let Some(home) = home {
        paths.push(home.join(".local/share/grok-build/resources/app/package.json"));
        paths.push(home.join(".local/share/cursor/resources/app/package.json"));
        paths.push(home.join(".local/share/flatpak/app/com.cursor.Cursor/current/active/files/share/cursor/resources/app/package.json"));
    }
    paths
}

#[cfg(target_os = "linux")]
fn linux_running_package_paths() -> Vec<PathBuf> {
    let mut paths = Vec::new();
    let Ok(entries) = fs::read_dir("/proc") else {
        return paths;
    };
    for entry in entries.flatten() {
        let name = entry.file_name();
        let Some(pid_str) = name.to_str() else {
            continue;
        };
        if !pid_str.bytes().all(|b| b.is_ascii_digit()) {
            continue;
        }
        let comm = fs::read_to_string(entry.path().join("comm")).unwrap_or_default();
        let comm = comm.trim();
        if !matches!(comm, "cursor" | "Cursor" | "grok-build") {
            continue;
        }
        let Ok(exe) = fs::read_link(entry.path().join("exe")) else {
            continue;
        };
        if let Some(parent) = exe.parent() {
            for rel in [
                "resources/app/package.json",
                "usr/share/cursor/resources/app/package.json",
            ] {
                let candidate = parent.join(rel);
                if candidate.is_file() && !paths.contains(&candidate) {
                    paths.push(candidate);
                }
            }
        }
    }
    paths
}

#[cfg(test)]
mod tests {
    use std::{
        sync::{
            atomic::{AtomicUsize, Ordering},
            Arc,
        },
        time::Duration,
    };

    use axum::{http::StatusCode, routing::get, Router};
    use tokio::net::TcpListener;

    use crate::{network::NetworkClients, storage::Store};

    use super::{
        classify_with_bounds, embedded_bounds, load_disk_cache, parse_remote_bounds,
        save_disk_cache, version_key, CompatibilityBounds, CompatibilityCache, CompatibilityFile,
        CursorCompatibility,
    };

    #[test]
    fn parses_stable_and_insider_versions() {
        let max = embedded_bounds().max;
        let max_str = format!("{}.{}.{}", max[0], max[1], max[2]);
        assert_eq!(version_key(&format!("{max_str}-insider+build")), Some(max));
        assert_eq!(version_key("unknown"), None);
    }

    #[test]
    fn compatibility_bounds_are_ordered_and_classify_versions() {
        let bounds = embedded_bounds();
        assert!(bounds.min <= bounds.max);
        assert_eq!(
            classify_with_bounds(
                &format!("{}.{}.{}", bounds.min[0], bounds.min[1], bounds.min[2]),
                bounds
            ),
            CursorCompatibility::InRange
        );
        assert_eq!(
            classify_with_bounds(
                &format!("{}.{}.{}", bounds.max[0], bounds.max[1], bounds.max[2]),
                bounds
            ),
            CursorCompatibility::InRange
        );
        assert_eq!(
            classify_with_bounds(&format!("{}.0.0", bounds.min[0].saturating_sub(1)), bounds),
            CursorCompatibility::Older
        );
        assert_eq!(
            classify_with_bounds(
                &format!("{}.{}.{}", bounds.max[0], bounds.max[1], bounds.max[2] + 1),
                bounds
            ),
            CursorCompatibility::Newer
        );
        assert_eq!(
            classify_with_bounds("unknown", bounds),
            CursorCompatibility::Unknown
        );
    }

    #[test]
    fn remote_parser_rejects_invalid_or_inverted_bounds() {
        let (bounds, _) =
            parse_remote_bounds(br#"{"min_version":"3.27.0","max_version":"3.99.0"}"#).unwrap();
        assert_eq!(bounds.min, [3, 27, 0]);
        assert_eq!(bounds.max, [3, 99, 0]);

        assert!(
            parse_remote_bounds(br#"{"min_version":"3.99.0","max_version":"3.27.0"}"#).is_err()
        );
        assert!(parse_remote_bounds(br#"{"min_version":"bad","max_version":"3.99.0"}"#).is_err());
        assert!(parse_remote_bounds(b"not json").is_err());
    }

    #[test]
    fn disk_cache_only_applies_to_matching_embedded_bounds() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("cursor-compatibility.json");
        let embedded = CompatibilityBounds {
            min: [3, 27, 0],
            max: [3, 32, 25],
        };
        let remote = CompatibilityFile {
            min_version: "3.27.0".into(),
            max_version: "3.33.23".into(),
        };
        save_disk_cache(&path, embedded, &remote).unwrap();

        assert_eq!(
            load_disk_cache(&path, embedded),
            Some(CompatibilityBounds {
                min: [3, 27, 0],
                max: [3, 33, 23],
            })
        );
        // After an app upgrade with newer embedded bounds, stale disk cache is ignored.
        let upgraded_embedded = CompatibilityBounds {
            min: [3, 27, 0],
            max: [3, 40, 0],
        };
        assert_eq!(load_disk_cache(&path, upgraded_embedded), None);
    }

    #[tokio::test]
    async fn refreshes_bounds_from_remote_source_respects_ttl_and_force_refresh() {
        let hits = Arc::new(AtomicUsize::new(0));
        let hits_for_route = hits.clone();
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let compatibility_url = format!("http://{addr}/compatibility.json");
        let app = Router::new()
            .route(
                "/compatibility-source.json",
                get(move || {
                    let compatibility_url = compatibility_url.clone();
                    async move { axum::Json(serde_json::json!({ "url": compatibility_url })) }
                }),
            )
            .route(
                "/compatibility.json",
                get(move || {
                    let hits = hits_for_route.clone();
                    async move {
                        let count = hits.fetch_add(1, Ordering::AcqRel);
                        let max = if count == 0 { "3.50.0" } else { "3.60.0" };
                        format!(r#"{{"min_version":"3.27.0","max_version":"{max}"}}"#)
                    }
                }),
            );
        let server = tokio::spawn(async move {
            axum::serve(listener, app).await.unwrap();
        });

        let store = Store::connect("sqlite::memory:").await.unwrap();
        let clients = NetworkClients::new(store);
        let dir = tempfile::tempdir().unwrap();
        let cache_path = dir.path().join("cursor-compatibility.json");
        let url = format!("http://{addr}/compatibility-source.json");

        let cache = CompatibilityCache::with_config(
            url.clone(),
            Some(cache_path.clone()),
            Duration::from_secs(300),
            Duration::from_secs(60),
            Duration::from_secs(2),
        );

        let mut updated = cache.inner.generation.subscribe();
        cache.refresh_if_stale(&clients, false).await;
        // No yield before the background fetch, even for a second reader.
        cache.refresh_if_stale(&clients, false).await;
        assert!(!updated.has_changed().unwrap());
        tokio::time::timeout(Duration::from_secs(3), updated.changed())
            .await
            .unwrap()
            .unwrap();
        assert_eq!(cache.current_bounds().max, [3, 50, 0]);
        assert_eq!(hits.load(Ordering::Acquire), 1);

        // Within TTL, normal status read serves cache without hitting remote.
        cache.refresh_if_stale(&clients, false).await;
        assert_eq!(cache.current_bounds().max, [3, 50, 0]);
        assert_eq!(hits.load(Ordering::Acquire), 1);

        // Force refresh bypasses TTL and fetches updated bounds.
        cache.refresh_if_stale(&clients, true).await;
        assert_eq!(cache.current_bounds().max, [3, 60, 0]);
        assert_eq!(hits.load(Ordering::Acquire), 2);

        // A fresh instance seeded from the same disk cache starts with 3.60.0 offline.
        let reloaded = CompatibilityCache::with_config(
            url,
            Some(cache_path),
            Duration::from_secs(300),
            Duration::from_secs(60),
            Duration::from_secs(2),
        );
        assert_eq!(reloaded.current_bounds().max, [3, 60, 0]);

        server.abort();
    }

    #[tokio::test]
    async fn falls_back_to_embedded_bounds_and_backs_off_on_remote_error() {
        let hits = Arc::new(AtomicUsize::new(0));
        let hits_for_route = hits.clone();
        let app = Router::new().route(
            "/compatibility.json",
            get(move || {
                let hits = hits_for_route.clone();
                async move {
                    hits.fetch_add(1, Ordering::AcqRel);
                    (StatusCode::INTERNAL_SERVER_ERROR, "upstream error")
                }
            }),
        );
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let server = tokio::spawn(async move {
            axum::serve(listener, app).await.unwrap();
        });

        let store = Store::connect("sqlite::memory:").await.unwrap();
        let clients = NetworkClients::new(store);
        let cache = CompatibilityCache::with_config(
            format!("http://{addr}/compatibility.json"),
            None,
            Duration::from_secs(300),
            Duration::from_secs(60),
            Duration::from_secs(2),
        );

        let mut updated = cache.inner.generation.subscribe();
        cache.refresh_if_stale(&clients, false).await;
        // No yield before the background fetch, even for a second reader.
        cache.refresh_if_stale(&clients, false).await;
        assert!(!updated.has_changed().unwrap());
        tokio::time::timeout(Duration::from_secs(3), updated.changed())
            .await
            .unwrap()
            .unwrap();
        assert_eq!(cache.current_bounds(), embedded_bounds());
        assert_eq!(hits.load(Ordering::Acquire), 1);

        // Within failure backoff, normal status read does not hammer remote.
        cache.refresh_if_stale(&clients, false).await;
        assert_eq!(hits.load(Ordering::Acquire), 1);

        // Invalidate (e.g. after proxy settings change) allows immediate retry.
        cache.invalidate();
        let mut updated = cache.inner.generation.subscribe();
        cache.refresh_if_stale(&clients, false).await;
        // No yield before the background fetch, even for a second reader.
        cache.refresh_if_stale(&clients, false).await;
        assert!(!updated.has_changed().unwrap());
        tokio::time::timeout(Duration::from_secs(3), updated.changed())
            .await
            .unwrap()
            .unwrap();
        assert_eq!(hits.load(Ordering::Acquire), 2);

        server.abort();
    }
}
