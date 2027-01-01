//! Remote plugin catalog (custom registries, OpenCode and GitHub topic discovery)
//! and verified ZIP / npm tarball installer.
mod github;
mod tagged;

use super::magpie::{Listing, Package};
use std::{
    collections::HashMap,
    fs,
    io::{Cursor, Read},
    path::{Component, Path, PathBuf},
    time::Duration,
};

use base64::{engine::general_purpose::STANDARD, Engine};
use flate2::read::GzDecoder;
use serde::{Deserialize, Serialize};
use sha1::Sha1;
use sha2::{Digest, Sha256, Sha512};

use super::{
    manifest::{
        community_plugin_id, load_opencode_manifest, validate_id, version_at_least,
        version_greater, PluginKind, PluginManifest, PluginSourceKind, PluginSourceMeta,
    },
    registry::PluginRegistry,
};
use crate::{storage::Store, Error, Result};

const FETCH_TIMEOUT: Duration = Duration::from_secs(20);
const DOWNLOAD_TIMEOUT: Duration = Duration::from_secs(90);
const MAX_ARCHIVE_BYTES: usize = 20 * 1024 * 1024;
const MAX_EXTRACTED_BYTES: u64 = 50 * 1024 * 1024;
const MAX_ARCHIVE_ENTRIES: usize = 1024;

const DEFAULT_NPM_REGISTRIES: [&str; 2] = [
    "https://registry.npmmirror.com",
    "https://registry.npmjs.org",
];

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RemotePluginInstallStatus {
    NotInstalled,
    UpdateAvailable,
    UpToDate,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PluginInstallPhase {
    Queued,
    Resolving,
    Downloading,
    Verifying,
    Extracting,
    Validating,
    Reloading,
    Completed,
    Failed,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PluginInstallProgress {
    pub task_id: String,
    pub target_id: String,
    pub name: String,
    pub phase: PluginInstallPhase,
    pub downloaded_bytes: u64,
    pub total_bytes: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RemotePluginItem {
    pub id: String,
    pub name: String,
    pub source: PluginSourceKind,
    pub kind: PluginKind,
    pub version: Option<String>,
    pub installed_version: Option<String>,
    pub status: RemotePluginInstallStatus,
    pub summary_zh: Option<String>,
    pub summary_en: Option<String>,
    pub author: Option<String>,
    pub icon_url: Option<String>,
    pub providers: Vec<String>,
    pub package_name: Option<String>,
    pub download_url: Option<String>,
    pub sha256: Option<String>,
    pub min_app_version: Option<String>,
    pub registry_url: String,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RemotePluginCatalog {
    pub items: Vec<RemotePluginItem>,
    pub errors: Vec<String>,
}

#[derive(Clone, Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct InstallRemotePluginInput {
    pub source: PluginSourceKind,
    #[serde(default)]
    pub task_id: Option<String>,
    #[serde(default)]
    pub id: Option<String>,
    #[serde(default)]
    pub name: Option<String>,
    #[serde(default)]
    pub package_name: Option<String>,
    #[serde(default)]
    pub download_url: Option<String>,
    #[serde(default)]
    pub sha256: Option<String>,
    #[serde(default)]
    pub icon_url: Option<String>,
    #[serde(default)]
    pub registry_url: Option<String>,
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct InstallRemotePluginResult {
    pub plugin_id: String,
    pub name: String,
    pub version: String,
    pub kind: PluginKind,
    pub source: PluginSourceKind,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct CustomRegistryResponse {
    #[serde(default)]
    plugins: Vec<CustomRegistryPlugin>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct CustomRegistryPlugin {
    #[serde(flatten)]
    listing: Listing,
    id: String,
    name: String,
    version: String,
    #[serde(default)]
    description: Option<String>,
    #[serde(default)]
    summary: Option<LocalizedSummary>,
    #[serde(default)]
    author: Option<String>,
    #[serde(default)]
    min_app_version: Option<String>,
    #[serde(default)]
    icon_url: Option<String>,
    #[serde(default)]
    icon: Option<String>,
    download_url: String,
    #[serde(default)]
    sha256: Option<String>,
    #[serde(default)]
    providers: Vec<String>,
}

#[derive(Debug, Deserialize)]
struct CommunityRegistryResponse {
    #[serde(default)]
    plugins: Vec<CommunityRegistryPlugin>,
}

#[derive(Debug, Deserialize)]
struct CommunityRegistryPlugin {
    package: String,
    name: String,
    #[serde(flatten)]
    listing: Listing,
    #[serde(default)]
    icon: Option<String>,
    #[serde(default)]
    providers: Vec<String>,
    #[serde(default)]
    summary: Option<LocalizedSummary>,
}

#[derive(Debug, Deserialize)]
struct LocalizedSummary {
    #[serde(default)]
    en: Option<String>,
    #[serde(default)]
    zh: Option<String>,
}

#[derive(Debug, Deserialize)]
struct NpmLatestMetadata {
    #[serde(flatten)]
    package: Package,
    #[serde(default)]
    repository: serde_json::Value,
    version: String,
    dist: NpmDist,
}

#[derive(Debug, Deserialize)]
struct NpmDist {
    tarball: String,
    #[serde(default)]
    shasum: Option<String>,
    #[serde(default)]
    integrity: Option<String>,
}

pub async fn fetch_catalog(
    store: &Store,
    registry: &PluginRegistry,
) -> Result<RemotePluginCatalog> {
    let settings = store.plugin_registry_settings().await?;
    let client = crate::network::client_builder(store)
        .await?
        .timeout(FETCH_TIMEOUT)
        .build()?;
    let installed_infos = registry.installed_manifests();
    let installed_map: HashMap<String, String> = installed_infos
        .iter()
        .map(|info| (info.manifest.id.clone(), info.manifest.version.clone()))
        .collect();

    let registries = fetch_catalog_with_client(
        &client,
        &settings.custom_registry_urls,
        settings
            .community_enabled
            .then_some(settings.community_registry_url.as_str())
            .filter(|url| !url.trim().is_empty()),
        &installed_map,
        &DEFAULT_NPM_REGISTRIES,
    );
    let (catalog, (tagged, warning)) = tokio::join!(
        registries,
        tagged::fetch(&client, settings.community_enabled)
    );
    let mut catalog = catalog?;
    catalog.errors.extend(warning);
    tagged::merge(&mut catalog, tagged, &installed_infos);

    let existing_ids: std::collections::HashSet<String> =
        catalog.items.iter().map(|item| item.id.clone()).collect();
    let direct_items = check_direct_installed_updates(
        &client,
        &installed_infos,
        &existing_ids,
        &DEFAULT_NPM_REGISTRIES,
    )
    .await;
    catalog.items.extend(direct_items);
    Ok(catalog)
}

async fn fetch_catalog_with_client(
    client: &reqwest::Client,
    custom_urls: &[String],
    community_url: Option<&str>,
    installed_versions: &HashMap<String, String>,
    npm_registries: &[&str],
) -> Result<RemotePluginCatalog> {
    let mut items = Vec::new();
    let mut errors = Vec::new();
    let mut seen_ids = std::collections::HashSet::new();

    for item in super::builtin::catalog_items(installed_versions) {
        if seen_ids.insert((item.source, item.id.clone())) {
            items.push(item);
        }
    }

    for url in custom_urls {
        match fetch_custom_registry(client, url, installed_versions).await {
            Ok(list) => {
                for item in list {
                    if seen_ids.insert((item.source, item.id.clone())) {
                        items.push(item);
                    }
                }
            }
            Err(error) => {
                errors.push(format!("{url}: {error}"));
            }
        }
    }

    if let Some(url) = community_url {
        match fetch_community_registry(client, url, installed_versions, npm_registries).await {
            Ok(list) => {
                for item in list {
                    if seen_ids.insert((item.source, item.id.clone())) {
                        items.push(item);
                    }
                }
            }
            Err(error) => {
                errors.push(format!("{url}: {error}"));
            }
        }
    }

    Ok(RemotePluginCatalog { items, errors })
}

async fn fetch_custom_registry(
    client: &reqwest::Client,
    url: &str,
    installed_versions: &HashMap<String, String>,
) -> Result<Vec<RemotePluginItem>> {
    let response = client
        .get(url)
        .header(reqwest::header::USER_AGENT, "CR-BYOK")
        .send()
        .await?;
    if !response.status().is_success() {
        return Err(Error::Provider(format!("HTTP {}", response.status())));
    }
    let body: CustomRegistryResponse = response.json().await?;
    let mut items = Vec::with_capacity(body.plugins.len());
    for entry in body.plugins {
        if !entry.listing.provider()
            || validate_id(&entry.id, "plugin id").is_err()
            || entry.download_url.trim().is_empty()
        {
            continue;
        }
        let installed_version = installed_versions.get(&entry.id).cloned();
        let status = match installed_version.as_deref() {
            None => RemotePluginInstallStatus::NotInstalled,
            Some(current) if version_greater(&entry.version, current) => {
                RemotePluginInstallStatus::UpdateAvailable
            }
            Some(_) => RemotePluginInstallStatus::UpToDate,
        };
        let (summary_zh, summary_en) = match entry.summary {
            Some(summary) => (summary.zh, summary.en),
            None => (entry.description.clone(), entry.description),
        };
        items.push(RemotePluginItem {
            id: entry.id,
            name: entry.name,
            source: PluginSourceKind::Custom,
            kind: PluginKind::Native,
            version: Some(entry.version),
            installed_version,
            status,
            summary_zh,
            summary_en,
            author: entry.author,
            icon_url: entry.icon_url.or(entry.icon),
            providers: entry.providers,
            package_name: None,
            download_url: Some(entry.download_url),
            sha256: entry.sha256,
            min_app_version: entry.min_app_version,
            registry_url: url.to_owned(),
        });
    }
    Ok(items)
}

async fn fetch_community_registry(
    client: &reqwest::Client,
    url: &str,
    installed_versions: &HashMap<String, String>,
    npm_registries: &[&str],
) -> Result<Vec<RemotePluginItem>> {
    let response = client
        .get(url)
        .header(reqwest::header::USER_AGENT, "CR-BYOK")
        .send()
        .await?;
    if !response.status().is_success() {
        return Err(Error::Provider(format!("HTTP {}", response.status())));
    }
    let body: CommunityRegistryResponse = response.json().await?;
    let mut items = Vec::new();
    let mut cached_dist_index: Option<Option<CommunityDistIndex>> = None;
    for entry in body.plugins {
        if !entry.listing.provider()
            || entry.providers.is_empty()
            || validate_npm_package_name(&entry.package).is_err()
        {
            continue;
        }
        let id = community_plugin_id(&entry.package);
        let installed_version = installed_versions.get(&id).cloned();
        // Query npm latest (with dist/index.json fallback) for installed community plugins.
        let latest_version = if installed_version.is_some() {
            match fetch_npm_latest(client, &entry.package, npm_registries).await {
                Ok(meta) if meta.package.require_provider().is_err() => continue,
                Ok(meta) => Some(meta.version),
                Err(_) => {
                    if cached_dist_index.is_none() {
                        let loaded = match community_dist_base(Some(url)) {
                            Some(dist_base) => {
                                fetch_community_dist_index(client, &dist_base).await.ok()
                            }
                            None => None,
                        };
                        cached_dist_index = Some(loaded);
                    }
                    cached_dist_index
                        .as_ref()
                        .and_then(|opt| opt.as_ref())
                        .and_then(|idx| dist_index_latest_version(idx, &entry.package))
                }
            }
        } else {
            None
        };
        let status = match (installed_version.as_deref(), latest_version.as_deref()) {
            (None, _) => RemotePluginInstallStatus::NotInstalled,
            (Some(current), Some(latest)) if version_greater(latest, current) => {
                RemotePluginInstallStatus::UpdateAvailable
            }
            (Some(_), _) => RemotePluginInstallStatus::UpToDate,
        };
        let (summary_zh, summary_en) = match entry.summary {
            Some(summary) => (summary.zh, summary.en),
            None => (None, None),
        };
        items.push(RemotePluginItem {
            id,
            name: entry.name,
            source: PluginSourceKind::Community,
            kind: PluginKind::Opencode,
            version: latest_version,
            installed_version,
            status,
            summary_zh,
            summary_en,
            author: Some("magpie-community".to_owned()),
            icon_url: entry.icon,
            providers: entry.providers,
            package_name: Some(entry.package),
            download_url: None,
            sha256: None,
            min_app_version: None,
            registry_url: url.to_owned(),
        });
    }
    Ok(items)
}

#[derive(Clone, Copy)]
struct ProgressSink<'a> {
    registry: &'a PluginRegistry,
    task_id: &'a str,
    target_id: &'a str,
    name: &'a str,
}

struct StagedPlugin {
    staging_dir: PathBuf,
    plugin_root: PathBuf,
    result: InstallRemotePluginResult,
}

pub async fn install_or_update(
    store: &Store,
    registry: &PluginRegistry,
    input: InstallRemotePluginInput,
) -> Result<InstallRemotePluginResult> {
    let target_id = input
        .id
        .clone()
        .filter(|value| !value.trim().is_empty())
        .or_else(|| input.package_name.as_deref().map(community_plugin_id))
        .unwrap_or_else(|| "plugin".to_owned());
    let task_id = input
        .task_id
        .clone()
        .map(|value| value.trim().to_owned())
        .filter(|value| !value.is_empty())
        .unwrap_or_else(|| format!("{target_id}-{}", uuid::Uuid::new_v4()));
    let display_name = input
        .name
        .clone()
        .filter(|value| !value.trim().is_empty())
        .or_else(|| input.package_name.clone())
        .unwrap_or_else(|| target_id.clone());

    let sink = ProgressSink {
        registry,
        task_id: &task_id,
        target_id: &target_id,
        name: &display_name,
    };

    emit_progress(Some(sink), PluginInstallPhase::Queued, 0, None, None).await;
    let _permit = registry.acquire_install_permit().await;
    emit_progress(Some(sink), PluginInstallPhase::Resolving, 0, None, None).await;

    let outcome: Result<InstallRemotePluginResult> = async {
        let client = crate::network::client_builder(store)
            .await?
            .timeout(DOWNLOAD_TIMEOUT)
            .build()?;
        let installed_root = registry.installed_root().to_path_buf();
        let app_version = registry.app_version().to_owned();

        let direct_spec = input
            .download_url
            .as_deref()
            .or(input.package_name.as_deref())
            .map(str::trim)
            .filter(|value| !value.is_empty())
            .map(str::to_owned);

        let result = if let Some(spec) = direct_spec.as_deref().filter(|s| is_local_path_spec(s)) {
            let staged =
                stage_from_local_path(&installed_root, &app_version, spec, input, Some(sink))
                    .await?;
            commit_and_reload(registry, &installed_root, staged, Some(sink)).await?
        } else if let Some(gh) = direct_spec.as_deref().and_then(parse_github_spec) {
            let staged = stage_from_github(
                &client,
                &installed_root,
                &app_version,
                gh,
                input,
                Some(sink),
            )
            .await?;
            commit_and_reload(registry, &installed_root, staged, Some(sink)).await?
        } else {
            match input.source {
                PluginSourceKind::Custom => {
                    let staged =
                        stage_custom_zip(&client, &installed_root, &app_version, input, Some(sink))
                            .await?;
                    commit_and_reload(registry, &installed_root, staged, Some(sink)).await?
                }
                PluginSourceKind::Community => {
                    let staged = stage_community_opencode(
                        &client,
                        &installed_root,
                        input,
                        &DEFAULT_NPM_REGISTRIES,
                        Some(sink),
                    )
                    .await?;
                    commit_and_reload(registry, &installed_root, staged, Some(sink)).await?
                }
                PluginSourceKind::Builtin => {
                    let plugin_id = input
                        .id
                        .as_deref()
                        .map(str::trim)
                        .filter(|value| !value.is_empty())
                        .ok_or_else(|| Error::Config("built-in plugin install requires id".into()))?
                        .to_owned();
                    emit_progress(Some(sink), PluginInstallPhase::Extracting, 0, None, None).await;
                    let _op_guard = registry.lock_plugin_op(&plugin_id).await;
                    let root = installed_root.clone();
                    let target_plugin_id = plugin_id.clone();
                    let installed = tokio::task::spawn_blocking(move || {
                        super::builtin::install_one(&root, &target_plugin_id)
                    })
                    .await
                    .map_err(|error| {
                        Error::Store(format!("built-in plugin install task failed: {error}"))
                    })??;
                    emit_progress(Some(sink), PluginInstallPhase::Reloading, 0, None, None).await;
                    registry.reload(Some(&installed.plugin_id)).await;
                    installed
                }
            }
        };
        Ok(result)
    }
    .await;

    match &outcome {
        Ok(_) => emit_progress(Some(sink), PluginInstallPhase::Completed, 0, None, None).await,
        Err(error) => {
            emit_progress(
                Some(sink),
                PluginInstallPhase::Failed,
                0,
                None,
                Some(error.to_string()),
            )
            .await;
        }
    }
    outcome
}

async fn commit_and_reload(
    registry: &PluginRegistry,
    installed_root: &Path,
    staged: StagedPlugin,
    sink: Option<ProgressSink<'_>>,
) -> Result<InstallRemotePluginResult> {
    let plugin_id = staged.result.plugin_id.clone();
    let _op_guard = registry.lock_plugin_op(&plugin_id).await;
    let existing = registry.installed_manifests();
    let root = installed_root.to_path_buf();
    let staging_dir = staged.staging_dir;
    let plugin_root = staged.plugin_root;
    let commit_id = plugin_id.clone();
    tokio::task::spawn_blocking(move || {
        let outcome = commit_staged_plugin(&root, &plugin_root, &commit_id, &existing);
        let _ = fs::remove_dir_all(&staging_dir);
        outcome
    })
    .await
    .map_err(|error| Error::Store(format!("plugin commit task failed: {error}")))??;
    emit_progress(sink, PluginInstallPhase::Reloading, 0, None, None).await;
    registry.reload(Some(&plugin_id)).await;
    Ok(staged.result)
}

async fn emit_progress(
    sink: Option<ProgressSink<'_>>,
    phase: PluginInstallPhase,
    downloaded_bytes: u64,
    total_bytes: Option<u64>,
    error: Option<String>,
) {
    if let Some(sink) = sink {
        sink.registry
            .set_install_progress(PluginInstallProgress {
                task_id: sink.task_id.to_owned(),
                target_id: sink.target_id.to_owned(),
                name: sink.name.to_owned(),
                phase,
                downloaded_bytes,
                total_bytes,
                error,
            })
            .await;
    }
}

async fn stage_custom_zip(
    client: &reqwest::Client,
    installed_root: &Path,
    app_version: &str,
    input: InstallRemotePluginInput,
    progress: Option<ProgressSink<'_>>,
) -> Result<StagedPlugin> {
    let download_url = input
        .download_url
        .as_deref()
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .ok_or_else(|| Error::Config("custom plugin install requires downloadUrl".into()))?;
    validate_download_url(download_url)?;

    let bytes = download_limited(client, download_url, progress).await?;
    let total_len = bytes.len() as u64;
    emit_progress(
        progress,
        PluginInstallPhase::Verifying,
        total_len,
        Some(total_len),
        None,
    )
    .await;
    let expected_sha = input
        .sha256
        .as_deref()
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .map(str::to_owned);
    emit_progress(
        progress,
        PluginInstallPhase::Extracting,
        total_len,
        Some(total_len),
        None,
    )
    .await;

    let root = installed_root.to_path_buf();
    let app_version = app_version.to_owned();
    tokio::task::spawn_blocking(move || -> Result<StagedPlugin> {
        if let Some(expected_sha) = expected_sha {
            let actual = hex::encode(Sha256::digest(&bytes));
            if !actual.eq_ignore_ascii_case(&expected_sha) {
                return Err(Error::Config(format!(
                    "plugin archive SHA-256 mismatch: expected {expected_sha}, got {actual}"
                )));
            }
        }
        let staging = create_staging_dir(&root)?;
        let staged = (|| -> Result<StagedPlugin> {
            extract_zip_safely(&bytes, &staging)?;
            let plugin_root = locate_manifest_root(&staging, "plugin.json")?;
            let manifest: PluginManifest =
                serde_json::from_slice(&fs::read(plugin_root.join("plugin.json"))?)?;
            manifest.validate(&plugin_root)?;
            if let Some(expected_id) = input.id.as_deref().filter(|id| !id.trim().is_empty()) {
                if manifest.id != expected_id {
                    return Err(Error::Config(format!(
                        "plugin archive id '{}' does not match requested id '{expected_id}'",
                        manifest.id
                    )));
                }
            }
            if let Some(minimum) = &manifest.min_app_version {
                if !version_at_least(&app_version, minimum) {
                    return Err(Error::Config(format!(
                        "plugin '{}' requires app version {minimum} or newer (current {app_version})",
                        manifest.id
                    )));
                }
            }
            let meta = PluginSourceMeta {
                source: PluginSourceKind::Custom,
                kind: PluginKind::Native,
                package_name: None,
                display_name: Some(manifest.name.clone()),
                registry_url: input.registry_url.clone(),
                icon_url: input.icon_url.clone(),
            };
            meta.write(&plugin_root)?;
            Ok(StagedPlugin {
                staging_dir: staging.clone(),
                plugin_root,
                result: InstallRemotePluginResult {
                    plugin_id: manifest.id,
                    name: manifest.name,
                    version: manifest.version,
                    kind: PluginKind::Native,
                    source: PluginSourceKind::Custom,
                },
            })
        })();
        if staged.is_err() {
            let _ = fs::remove_dir_all(&staging);
        }
        staged
    })
    .await
    .map_err(|error| Error::Store(format!("plugin zip stage task failed: {error}")))?
}

#[derive(Debug, PartialEq, Eq)]
struct GithubSpec {
    owner: String,
    repo: String,
    git_ref: String,
    subpath: Option<String>,
}

fn is_local_path_spec(raw: &str) -> bool {
    let trimmed = raw.trim();
    if trimmed.starts_with('/')
        || trimmed.starts_with("~/")
        || trimmed.starts_with("./")
        || trimmed.starts_with("../")
        || trimmed.starts_with("file://")
    {
        return true;
    }
    let bytes = trimmed.as_bytes();
    bytes.len() >= 3
        && bytes[0].is_ascii_alphabetic()
        && bytes[1] == b':'
        && (bytes[2] == b'\\' || bytes[2] == b'/')
}

fn parse_github_spec(raw: &str) -> Option<GithubSpec> {
    let trimmed = raw.trim();
    if let Some(rest) = trimmed
        .strip_prefix("github:")
        .or_else(|| trimmed.strip_prefix("gh:"))
    {
        let (head, fragment) = match rest.split_once('#') {
            Some((left, right)) => (left, Some(right)),
            None => (rest, None),
        };
        let mut parts = head.split('/').filter(|part| !part.is_empty());
        let owner = parts.next()?.to_owned();
        let repo = parts.next()?.trim_end_matches(".git").to_owned();
        let mut subpath_parts: Vec<&str> = parts.collect();
        let git_ref = match fragment {
            Some(frag) if !frag.is_empty() => match frag.split_once('/') {
                Some((ref_part, sub_part)) => {
                    if !sub_part.is_empty() {
                        subpath_parts.extend(sub_part.split('/').filter(|s| !s.is_empty()));
                    }
                    ref_part.to_owned()
                }
                None => frag.to_owned(),
            },
            _ => "HEAD".to_owned(),
        };
        if !is_safe_github_segment(&owner) || !is_safe_github_segment(&repo) {
            return None;
        }
        let subpath = if subpath_parts.is_empty() {
            None
        } else {
            Some(subpath_parts.join("/"))
        };
        return Some(GithubSpec {
            owner,
            repo,
            git_ref,
            subpath,
        });
    }

    let parsed = url::Url::parse(trimmed).ok()?;
    if parsed.host_str() != Some("github.com") {
        return None;
    }
    let segments: Vec<&str> = parsed
        .path_segments()?
        .filter(|segment| !segment.is_empty())
        .collect();
    if segments.len() < 2 {
        return None;
    }
    // 跳过 releases/archive 等直接下载链接，交给普通 URL 下载逻辑处理。
    if matches!(segments.get(2).copied(), Some("releases" | "archive")) {
        return None;
    }
    let owner = segments[0].to_owned();
    let repo = segments[1].trim_end_matches(".git").to_owned();
    if !is_safe_github_segment(&owner) || !is_safe_github_segment(&repo) {
        return None;
    }
    let (git_ref, subpath) = if segments.get(2).copied() == Some("tree") && segments.len() >= 4 {
        let sub = if segments.len() > 4 {
            Some(segments[4..].join("/"))
        } else {
            None
        };
        (segments[3].to_owned(), sub)
    } else {
        ("HEAD".to_owned(), None)
    };
    Some(GithubSpec {
        owner,
        repo,
        git_ref,
        subpath,
    })
}

fn is_safe_github_segment(value: &str) -> bool {
    !matches!(value, "" | "." | "..")
        && value.len() <= 100
        && value
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_' | b'.'))
}

async fn stage_from_github(
    client: &reqwest::Client,
    installed_root: &Path,
    app_version: &str,
    spec: GithubSpec,
    input: InstallRemotePluginInput,
    progress: Option<ProgressSink<'_>>,
) -> Result<StagedPlugin> {
    let tarball_url = format!(
        "https://codeload.github.com/{}/{}/tar.gz/{}",
        spec.owner, spec.repo, spec.git_ref
    );
    validate_download_url(&tarball_url)?;
    let bytes = download_limited(client, &tarball_url, progress).await?;
    let total_len = bytes.len() as u64;
    emit_progress(
        progress,
        PluginInstallPhase::Extracting,
        total_len,
        Some(total_len),
        None,
    )
    .await;

    let root = installed_root.to_path_buf();
    let app_version = app_version.to_owned();
    tokio::task::spawn_blocking(move || -> Result<StagedPlugin> {
        let staging = create_staging_dir(&root)?;
        let staged = (|| -> Result<StagedPlugin> {
            extract_tgz_safely(&bytes, &staging)?;
            let search_root = resolve_github_staging_root(&staging, spec.subpath.as_deref())?;
            let mut origin = format!("github:{}/{}", spec.owner, spec.repo);
            if spec.git_ref != "HEAD" {
                origin.push('#');
                origin.push_str(&spec.git_ref);
            }
            if let Some(sub) = &spec.subpath {
                origin.push('/');
                origin.push_str(sub);
            }
            stage_auto_detected_plugin(&staging, &search_root, &app_version, &input, Some(origin))
        })();
        if staged.is_err() {
            let _ = fs::remove_dir_all(&staging);
        }
        staged
    })
    .await
    .map_err(|error| Error::Store(format!("github plugin stage task failed: {error}")))?
}

fn resolve_github_staging_root(staging: &Path, subpath: Option<&str>) -> Result<PathBuf> {
    let entries: Vec<PathBuf> = fs::read_dir(staging)?
        .filter_map(|entry| entry.ok().map(|e| e.path()))
        .filter(|path| path.is_dir())
        .collect();
    let repo_root = if entries.len() == 1 {
        entries[0].clone()
    } else {
        staging.to_path_buf()
    };
    if let Some(sub) = subpath {
        let rel = safe_relative_path(Path::new(sub))?;
        let target = repo_root.join(rel);
        if !target.is_dir() {
            return Err(Error::Config(format!(
                "subpath '{sub}' not found in GitHub repository"
            )));
        }
        Ok(target)
    } else {
        Ok(repo_root)
    }
}

async fn stage_from_local_path(
    installed_root: &Path,
    app_version: &str,
    raw_path: &str,
    input: InstallRemotePluginInput,
    progress: Option<ProgressSink<'_>>,
) -> Result<StagedPlugin> {
    let source_path = expand_local_path(raw_path)?;
    if !source_path.exists() {
        return Err(Error::Config(format!(
            "local plugin path does not exist: {}",
            source_path.display()
        )));
    }
    emit_progress(progress, PluginInstallPhase::Extracting, 0, None, None).await;
    let root = installed_root.to_path_buf();
    let app_version = app_version.to_owned();
    tokio::task::spawn_blocking(move || -> Result<StagedPlugin> {
        let staging = create_staging_dir(&root)?;
        let staged = (|| -> Result<StagedPlugin> {
            if source_path.is_dir() {
                let mut count = 0usize;
                let mut total_bytes = 0u64;
                copy_local_dir_safely(&source_path, &staging, &mut count, &mut total_bytes)?;
            } else {
                let bytes = fs::read(&source_path)?;
                if bytes.len() > MAX_ARCHIVE_BYTES {
                    return Err(Error::Config(format!(
                        "plugin archive exceeds {} MiB limit",
                        MAX_ARCHIVE_BYTES / (1024 * 1024)
                    )));
                }
                let lower = source_path.to_string_lossy().to_ascii_lowercase();
                if lower.ends_with(".tgz") || lower.ends_with(".tar.gz") {
                    extract_tgz_safely(&bytes, &staging)?;
                } else {
                    extract_zip_safely(&bytes, &staging)?;
                }
            }
            stage_auto_detected_plugin(
                &staging,
                &staging,
                &app_version,
                &input,
                Some(source_path.display().to_string()),
            )
        })();
        if staged.is_err() {
            let _ = fs::remove_dir_all(&staging);
        }
        staged
    })
    .await
    .map_err(|error| Error::Store(format!("local plugin stage task failed: {error}")))?
}

fn expand_local_path(raw: &str) -> Result<PathBuf> {
    let trimmed = raw.trim();
    if let Some(rest) = trimmed.strip_prefix("file://") {
        let url = url::Url::parse(trimmed)
            .map_err(|error| Error::Config(format!("invalid file URL: {error}")))?;
        return url
            .to_file_path()
            .map_err(|()| Error::Config(format!("invalid local file path: {rest}")));
    }
    if let Some(rest) = trimmed.strip_prefix("~/") {
        let home = std::env::var_os("HOME")
            .or_else(|| std::env::var_os("USERPROFILE"))
            .ok_or_else(|| Error::Config("could not resolve home directory for '~/'".into()))?;
        return Ok(PathBuf::from(home).join(rest));
    }
    Ok(PathBuf::from(trimmed))
}

fn copy_local_dir_safely(
    source: &Path,
    destination: &Path,
    count: &mut usize,
    total_bytes: &mut u64,
) -> Result<()> {
    fs::create_dir_all(destination)?;
    for entry in fs::read_dir(source)? {
        let entry = entry?;
        let name = entry.file_name();
        let name_str = name.to_string_lossy();
        if matches!(name_str.as_ref(), ".git" | ".DS_Store") {
            continue;
        }
        let file_type = entry.file_type()?;
        if file_type.is_symlink() {
            continue;
        }
        let src_path = entry.path();
        let dst_path = destination.join(&name);
        if file_type.is_dir() {
            copy_local_dir_safely(&src_path, &dst_path, count, total_bytes)?;
        } else if file_type.is_file() {
            *count += 1;
            if *count > MAX_ARCHIVE_ENTRIES {
                return Err(Error::Config(
                    "local plugin directory contains too many files".into(),
                ));
            }
            let len = entry.metadata()?.len();
            *total_bytes = total_bytes.saturating_add(len);
            if *total_bytes > MAX_EXTRACTED_BYTES {
                return Err(Error::Config(
                    "local plugin directory exceeds maximum size limit".into(),
                ));
            }
            fs::copy(&src_path, &dst_path)?;
        }
    }
    Ok(())
}

fn stage_auto_detected_plugin(
    staging_dir: &Path,
    search_root: &Path,
    app_version: &str,
    input: &InstallRemotePluginInput,
    origin_label: Option<String>,
) -> Result<StagedPlugin> {
    if let Ok(plugin_root) = locate_manifest_root(search_root, "plugin.json") {
        if input.source == PluginSourceKind::Community && input.id.is_some() {
            return Err(Error::Config(
                "community archive must be an OpenCode provider".into(),
            ));
        }
        let manifest: PluginManifest =
            serde_json::from_slice(&fs::read(plugin_root.join("plugin.json"))?)?;
        manifest.validate(&plugin_root)?;
        if let Some(minimum) = &manifest.min_app_version {
            if !version_at_least(app_version, minimum) {
                return Err(Error::Config(format!(
                    "plugin '{}' requires app version {minimum} or newer (current {app_version})",
                    manifest.id
                )));
            }
        }
        let meta = PluginSourceMeta {
            source: PluginSourceKind::Custom,
            kind: PluginKind::Native,
            package_name: None,
            display_name: Some(manifest.name.clone()),
            registry_url: origin_label.or_else(|| input.registry_url.clone()),
            icon_url: input.icon_url.clone(),
        };
        meta.write(&plugin_root)?;
        return Ok(StagedPlugin {
            staging_dir: staging_dir.to_path_buf(),
            plugin_root,
            result: InstallRemotePluginResult {
                plugin_id: manifest.id,
                name: manifest.name,
                version: manifest.version,
                kind: PluginKind::Native,
                source: PluginSourceKind::Custom,
            },
        });
    }

    if let Ok(plugin_root) = locate_manifest_root(search_root, "package.json") {
        let source_meta = PluginSourceMeta {
            source: PluginSourceKind::Community,
            kind: PluginKind::Opencode,
            package_name: input.package_name.clone(),
            display_name: input.name.clone(),
            registry_url: origin_label.or_else(|| input.registry_url.clone()),
            icon_url: input.icon_url.clone(),
        };
        let manifest = load_opencode_manifest(&plugin_root, Some(&source_meta))?;
        if input.id.as_ref().is_some_and(|id| id != &manifest.id) {
            return Err(Error::Config(
                "GitHub plugin ID differs from requested ID".into(),
            ));
        }
        source_meta.write(&plugin_root)?;
        return Ok(StagedPlugin {
            staging_dir: staging_dir.to_path_buf(),
            plugin_root,
            result: InstallRemotePluginResult {
                plugin_id: manifest.id,
                name: manifest.name,
                version: manifest.version,
                kind: PluginKind::Opencode,
                source: PluginSourceKind::Community,
            },
        });
    }

    Err(Error::Config(
        "plugin source contains neither plugin.json nor package.json".into(),
    ))
}

async fn stage_community_opencode(
    client: &reqwest::Client,
    installed_root: &Path,
    input: InstallRemotePluginInput,
    npm_registries: &[&str],
    progress: Option<ProgressSink<'_>>,
) -> Result<StagedPlugin> {
    let package_name = input
        .package_name
        .as_deref()
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .ok_or_else(|| Error::Config("community plugin install requires packageName".into()))?
        .to_owned();
    validate_npm_package_name(&package_name)?;

    emit_progress(progress, PluginInstallPhase::Resolving, 0, None, None).await;
    let meta = match fetch_npm_latest(client, &package_name, npm_registries).await {
        Ok(meta) => meta,
        Err(npm_err) => {
            if let Some(dist_base) = community_dist_base(input.registry_url.as_deref()) {
                match fetch_community_dist_latest(client, &dist_base, &package_name).await {
                    Ok(meta) => meta,
                    Err(_) => return Err(npm_err),
                }
            } else {
                return Err(npm_err);
            }
        }
    };
    meta.package.require_provider()?;
    if let Some(repo) = input
        .registry_url
        .as_deref()
        .and_then(|url| url.strip_prefix("https://github.com/"))
        .filter(|repo| tagged::valid_repo(repo))
    {
        if !github::same_repo(&meta.repository, repo) {
            return Err(Error::Config(
                "npm package does not belong to the selected GitHub repository".into(),
            ));
        }
    }
    validate_download_url(&meta.dist.tarball)?;
    let bytes = download_limited(client, &meta.dist.tarball, progress).await?;
    let total_len = bytes.len() as u64;
    emit_progress(
        progress,
        PluginInstallPhase::Verifying,
        total_len,
        Some(total_len),
        None,
    )
    .await;
    emit_progress(
        progress,
        PluginInstallPhase::Extracting,
        total_len,
        Some(total_len),
        None,
    )
    .await;

    let root = installed_root.to_path_buf();
    tokio::task::spawn_blocking(move || -> Result<StagedPlugin> {
        verify_npm_integrity(&bytes, &meta.dist)?;
        let staging = create_staging_dir(&root)?;
        let staged = (|| -> Result<StagedPlugin> {
            extract_tgz_safely(&bytes, &staging)?;
            let plugin_root = locate_manifest_root(&staging, "package.json")?;
            let source_meta = PluginSourceMeta {
                source: PluginSourceKind::Community,
                kind: PluginKind::Opencode,
                package_name: Some(package_name),
                display_name: input.name.clone(),
                registry_url: input.registry_url.clone(),
                icon_url: input.icon_url.clone(),
            };
            let manifest = load_opencode_manifest(&plugin_root, Some(&source_meta))?;
            if input.id.as_ref().is_some_and(|id| id != &manifest.id) {
                return Err(Error::Config(
                    "npm plugin ID differs from requested ID".into(),
                ));
            }
            source_meta.write(&plugin_root)?;
            Ok(StagedPlugin {
                staging_dir: staging.clone(),
                plugin_root,
                result: InstallRemotePluginResult {
                    plugin_id: manifest.id,
                    name: manifest.name,
                    version: manifest.version,
                    kind: PluginKind::Opencode,
                    source: PluginSourceKind::Community,
                },
            })
        })();
        if staged.is_err() {
            let _ = fs::remove_dir_all(&staging);
        }
        staged
    })
    .await
    .map_err(|error| Error::Store(format!("community plugin stage task failed: {error}")))?
}
async fn fetch_npm_latest(
    client: &reqwest::Client,
    package_name: &str,
    npm_registries: &[&str],
) -> Result<NpmLatestMetadata> {
    let encoded = package_name.replace('/', "%2f");
    let mut last_error = None;
    for base in npm_registries {
        let url = format!("{}/{}/latest", base.trim_end_matches('/'), encoded);
        match client
            .get(&url)
            .header(reqwest::header::ACCEPT, "application/json")
            .header(reqwest::header::USER_AGENT, "CR-BYOK")
            .send()
            .await
        {
            Ok(response) if response.status().is_success() => {
                return Ok(response.json::<NpmLatestMetadata>().await?);
            }
            Ok(response) => {
                last_error = Some(format!("{base}: HTTP {}", response.status()));
            }
            Err(error) => {
                last_error = Some(format!("{base}: {error}"));
            }
        }
    }
    Err(Error::Provider(format!(
        "failed to resolve npm package '{package_name}': {}",
        last_error.unwrap_or_else(|| "no registries available".into())
    )))
}

const DEFAULT_COMMUNITY_DIST_BASE: &str =
    "https://raw.githubusercontent.com/magpie-community/plugins/dist";

#[derive(Debug, Deserialize)]
struct CommunityDistIndex {
    #[serde(default)]
    packages: HashMap<String, CommunityDistPackage>,
}

#[derive(Debug, Deserialize)]
struct CommunityDistPackage {
    #[serde(default)]
    latest: Option<String>,
    #[serde(default)]
    versions: HashMap<String, CommunityDistVersion>,
}

#[derive(Debug, Deserialize)]
struct CommunityDistVersion {
    file: String,
    #[serde(default)]
    integrity: Option<String>,
}

fn community_dist_base(registry_url: Option<&str>) -> Option<String> {
    if let Some(url) = registry_url.map(str::trim).filter(|v| !v.is_empty()) {
        if let Some(prefix) = url.strip_suffix("/main/registry.json") {
            return Some(format!("{prefix}/dist"));
        }
        if url.starts_with("http://127.0.0.1") || url.starts_with("http://localhost") {
            return None;
        }
    }
    Some(DEFAULT_COMMUNITY_DIST_BASE.to_owned())
}

async fn fetch_community_dist_index(
    client: &reqwest::Client,
    dist_base: &str,
) -> Result<CommunityDistIndex> {
    let index_url = format!("{}/index.json", dist_base.trim_end_matches('/'));
    let response = client
        .get(&index_url)
        .header(reqwest::header::ACCEPT, "application/json")
        .header(reqwest::header::USER_AGENT, "CR-BYOK")
        .send()
        .await?;
    if !response.status().is_success() {
        return Err(Error::Provider(format!(
            "community dist index HTTP {}",
            response.status()
        )));
    }
    Ok(response.json::<CommunityDistIndex>().await?)
}

fn dist_index_latest_version(index: &CommunityDistIndex, package_name: &str) -> Option<String> {
    let pkg = index.packages.get(package_name)?;
    pkg.latest
        .as_deref()
        .or_else(|| pkg.versions.keys().next().map(String::as_str))
        .map(str::to_owned)
}

async fn fetch_community_dist_latest(
    client: &reqwest::Client,
    dist_base: &str,
    package_name: &str,
) -> Result<NpmLatestMetadata> {
    let index = fetch_community_dist_index(client, dist_base).await?;
    let pkg = index.packages.get(package_name).ok_or_else(|| {
        Error::Provider(format!(
            "package '{package_name}' not found in community dist index"
        ))
    })?;
    let version = pkg
        .latest
        .as_deref()
        .or_else(|| pkg.versions.keys().next().map(String::as_str))
        .ok_or_else(|| {
            Error::Provider(format!(
                "package '{package_name}' has no published version in community dist index"
            ))
        })?;
    let entry = pkg.versions.get(version).ok_or_else(|| {
        Error::Provider(format!(
            "package '{package_name}@{version}' missing from community dist index"
        ))
    })?;
    let tarball = format!(
        "{}/{}",
        dist_base.trim_end_matches('/'),
        entry.file.trim_start_matches('/')
    );
    Ok(NpmLatestMetadata {
        package: Package::default(),
        repository: serde_json::Value::Null,
        version: version.to_owned(),
        dist: NpmDist {
            tarball,
            shasum: None,
            integrity: entry.integrity.clone(),
        },
    })
}

async fn fetch_github_manifest_version(
    client: &reqwest::Client,
    spec: &GithubSpec,
    kind: PluginKind,
) -> Option<String> {
    let file_name = match kind {
        PluginKind::Native => "plugin.json",
        PluginKind::Opencode => "package.json",
    };
    let subpath = spec
        .subpath
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(|s| format!("{}/", s.trim_matches('/')))
        .unwrap_or_default();
    let url = format!(
        "https://raw.githubusercontent.com/{}/{}/{}/{}{}",
        spec.owner, spec.repo, spec.git_ref, subpath, file_name
    );
    let response = client
        .get(&url)
        .header(reqwest::header::ACCEPT, "application/json")
        .header(reqwest::header::USER_AGENT, "CR-BYOK")
        .send()
        .await
        .ok()?;
    if !response.status().is_success() {
        return None;
    }
    let body: serde_json::Value = response.json().await.ok()?;
    if kind == PluginKind::Opencode {
        serde_json::from_value::<Package>(body.clone())
            .ok()?
            .require_provider()
            .ok()?;
    }
    body.get("version")
        .and_then(|v| v.as_str())
        .map(str::trim)
        .filter(|v| !v.is_empty())
        .map(str::to_owned)
}

async fn check_direct_installed_updates(
    client: &reqwest::Client,
    installed_infos: &[super::catalog::StaticPluginInfo],
    existing_ids: &std::collections::HashSet<String>,
    npm_registries: &[&str],
) -> Vec<RemotePluginItem> {
    let mut items = Vec::new();
    for info in installed_infos {
        if existing_ids.contains(&info.manifest.id) {
            continue;
        }
        let Some(meta) = PluginSourceMeta::read(&info.directory) else {
            continue;
        };

        let github_origin = meta
            .registry_url
            .as_deref()
            .filter(|url| {
                parse_github_spec(url).is_some()
                    && (meta.package_name.is_none() || !url.starts_with("https://github.com/"))
            })
            .map(str::to_owned);

        let (latest_version, package_name, download_url, registry_url) =
            if let Some(origin) = github_origin {
                let spec = parse_github_spec(&origin).unwrap();
                let latest = fetch_github_manifest_version(client, &spec, info.kind).await;
                (latest, None, Some(origin.clone()), origin)
            } else if let Some(pkg) = meta
                .package_name
                .as_deref()
                .map(str::trim)
                .filter(|v| !v.is_empty())
            {
                let latest = fetch_npm_latest(client, pkg, npm_registries)
                    .await
                    .ok()
                    .filter(|m| m.package.require_provider().is_ok())
                    .map(|m| m.version);
                (
                    latest,
                    Some(pkg.to_owned()),
                    None,
                    meta.registry_url.clone().unwrap_or_default(),
                )
            } else {
                continue;
            };

        let Some(latest) = latest_version else {
            continue;
        };
        if !version_greater(&latest, &info.manifest.version) {
            continue;
        }
        items.push(RemotePluginItem {
            id: info.manifest.id.clone(),
            name: meta
                .display_name
                .unwrap_or_else(|| info.manifest.name.clone()),
            source: info.source,
            kind: info.kind,
            version: Some(latest),
            installed_version: Some(info.manifest.version.clone()),
            status: RemotePluginInstallStatus::UpdateAvailable,
            summary_zh: None,
            summary_en: None,
            author: info.manifest.author.clone(),
            icon_url: meta.icon_url,
            providers: Vec::new(),
            package_name,
            download_url,
            sha256: None,
            min_app_version: info.manifest.min_app_version.clone(),
            registry_url,
        });
    }
    items
}

fn verify_npm_integrity(bytes: &[u8], dist: &NpmDist) -> Result<()> {
    if let Some(integrity) = dist.integrity.as_deref() {
        if let Some(expected_b64) = integrity.strip_prefix("sha512-") {
            let actual = STANDARD.encode(Sha512::digest(bytes));
            if actual != expected_b64.trim() {
                return Err(Error::Config(
                    "community plugin tarball SHA-512 integrity check failed".into(),
                ));
            }
            return Ok(());
        }
    }
    if let Some(shasum) = dist.shasum.as_deref() {
        let actual = hex::encode(Sha1::digest(bytes));
        if !actual.eq_ignore_ascii_case(shasum.trim()) {
            return Err(Error::Config(format!(
                "community plugin tarball SHA-1 mismatch: expected {shasum}, got {actual}"
            )));
        }
        return Ok(());
    }
    Err(Error::Config(
        "community plugin metadata missing integrity checksum".into(),
    ))
}

fn validate_npm_package_name(name: &str) -> Result<()> {
    let valid = match name.split_once('/') {
        Some((scope, package)) => {
            scope.starts_with('@')
                && scope.len() > 1
                && !scope[1..].contains('@')
                && !package.is_empty()
                && !package.contains(['@', '/'])
        }
        None => !name.is_empty() && !name.contains('@'),
    } && name != "."
        && name.len() <= 214
        && !name.contains("..")
        && !name.contains('\\')
        && name
            .chars()
            .all(|ch| ch.is_ascii_alphanumeric() || matches!(ch, '@' | '/' | '-' | '_' | '.'));
    if valid {
        Ok(())
    } else {
        Err(Error::Config(format!("invalid npm package name: {name}")))
    }
}

fn validate_download_url(raw: &str) -> Result<()> {
    let parsed = url::Url::parse(raw)
        .map_err(|error| Error::Config(format!("invalid download URL: {error}")))?;
    let host = parsed
        .host_str()
        .ok_or_else(|| Error::Config("download URL missing host".into()))?;
    let is_loopback = matches!(host, "localhost" | "127.0.0.1" | "::1");
    if parsed.scheme() != "https" && !(parsed.scheme() == "http" && is_loopback) {
        return Err(Error::Config(
            "plugin download URL must use https (or http for localhost)".into(),
        ));
    }
    Ok(())
}

async fn download_limited(
    client: &reqwest::Client,
    url: &str,
    progress: Option<ProgressSink<'_>>,
) -> Result<Vec<u8>> {
    let mut response = client
        .get(url)
        .header(reqwest::header::USER_AGENT, "CR-BYOK")
        .send()
        .await?;
    if !response.status().is_success() {
        return Err(Error::Provider(format!(
            "download failed with HTTP {}",
            response.status()
        )));
    }
    let total = response.content_length();
    if let Some(len) = total {
        if len as usize > MAX_ARCHIVE_BYTES {
            return Err(Error::Config(format!(
                "plugin archive exceeds {} MiB limit",
                MAX_ARCHIVE_BYTES / (1024 * 1024)
            )));
        }
    }
    emit_progress(progress, PluginInstallPhase::Downloading, 0, total, None).await;
    let mut bytes = Vec::new();
    while let Some(chunk) = response.chunk().await? {
        if bytes.len().saturating_add(chunk.len()) > MAX_ARCHIVE_BYTES {
            return Err(Error::Config(format!(
                "plugin archive exceeds {} MiB limit",
                MAX_ARCHIVE_BYTES / (1024 * 1024)
            )));
        }
        bytes.extend_from_slice(&chunk);
        emit_progress(
            progress,
            PluginInstallPhase::Downloading,
            bytes.len() as u64,
            total,
            None,
        )
        .await;
    }
    Ok(bytes)
}

fn create_staging_dir(installed_root: &Path) -> Result<PathBuf> {
    fs::create_dir_all(installed_root)?;
    let staging = installed_root.join(format!(".staging-{}", uuid::Uuid::new_v4()));
    fs::create_dir_all(&staging)?;
    Ok(staging)
}

fn safe_relative_path(raw: &Path) -> Result<PathBuf> {
    let mut clean = PathBuf::new();
    for component in raw.components() {
        match component {
            Component::Normal(part) => clean.push(part),
            Component::CurDir => {}
            Component::ParentDir | Component::RootDir | Component::Prefix(_) => {
                return Err(Error::Config(format!(
                    "archive entry escapes target directory: {}",
                    raw.display()
                )));
            }
        }
    }
    Ok(clean)
}

fn extract_zip_safely(bytes: &[u8], destination: &Path) -> Result<()> {
    let mut archive = zip::ZipArchive::new(Cursor::new(bytes))
        .map_err(|error| Error::Config(format!("invalid plugin ZIP archive: {error}")))?;
    if archive.len() > MAX_ARCHIVE_ENTRIES {
        return Err(Error::Config(
            "plugin archive contains too many entries".into(),
        ));
    }
    let mut total_written: u64 = 0;
    for index in 0..archive.len() {
        let mut entry = archive
            .by_index(index)
            .map_err(|error| Error::Config(format!("failed reading ZIP entry: {error}")))?;
        if entry.is_symlink() {
            return Err(Error::Config(
                "plugin ZIP archive must not contain symlinks".into(),
            ));
        }
        let enclosed = entry
            .enclosed_name()
            .ok_or_else(|| Error::Config("plugin ZIP entry has unsafe path".into()))?;
        let rel = safe_relative_path(&enclosed)?;
        if rel.as_os_str().is_empty() {
            continue;
        }
        let out_path = destination.join(&rel);
        if entry.is_dir() {
            fs::create_dir_all(&out_path)?;
            continue;
        }
        if let Some(parent) = out_path.parent() {
            fs::create_dir_all(parent)?;
        }
        let mut file = fs::File::create(&out_path)?;
        let mut limited = (&mut entry).take(MAX_EXTRACTED_BYTES.saturating_sub(total_written) + 1);
        let written = std::io::copy(&mut limited, &mut file)?;
        total_written = total_written.saturating_add(written);
        if total_written > MAX_EXTRACTED_BYTES {
            return Err(Error::Config(
                "plugin archive exceeds extracted size limit".into(),
            ));
        }
    }
    Ok(())
}

fn extract_tgz_safely(bytes: &[u8], destination: &Path) -> Result<()> {
    let gz = GzDecoder::new(Cursor::new(bytes));
    let mut archive = tar::Archive::new(gz);
    let mut count = 0usize;
    let mut total_written: u64 = 0;
    for entry in archive.entries()? {
        count += 1;
        if count > MAX_ARCHIVE_ENTRIES {
            return Err(Error::Config(
                "plugin tarball contains too many entries".into(),
            ));
        }
        let mut entry = entry?;
        let entry_type = entry.header().entry_type();
        if entry_type.is_symlink() || entry_type.is_hard_link() {
            return Err(Error::Config(
                "plugin tarball must not contain links".into(),
            ));
        }
        if !entry_type.is_file() && !entry_type.is_dir() {
            continue;
        }
        let raw_path = entry.path()?.into_owned();
        let rel = safe_relative_path(&raw_path)?;
        if rel.as_os_str().is_empty() {
            continue;
        }
        let out_path = destination.join(&rel);
        if entry_type.is_dir() {
            fs::create_dir_all(&out_path)?;
            continue;
        }
        if let Some(parent) = out_path.parent() {
            fs::create_dir_all(parent)?;
        }
        let mut file = fs::File::create(&out_path)?;
        let mut limited = (&mut entry).take(MAX_EXTRACTED_BYTES.saturating_sub(total_written) + 1);
        let written = std::io::copy(&mut limited, &mut file)?;
        total_written = total_written.saturating_add(written);
        if total_written > MAX_EXTRACTED_BYTES {
            return Err(Error::Config(
                "plugin tarball exceeds extracted size limit".into(),
            ));
        }
    }
    Ok(())
}

/// Supports archives that extract files either at root or inside a single top-level directory
/// (such as npm's `package/` or GitHub release ZIP `<plugin-name>/`).
fn locate_manifest_root(staging: &Path, marker: &str) -> Result<PathBuf> {
    if staging.join(marker).is_file() {
        return Ok(staging.to_path_buf());
    }
    let mut subdirs = Vec::new();
    for entry in fs::read_dir(staging)? {
        let entry = entry?;
        let name = entry.file_name();
        let name_str = name.to_string_lossy();
        if name_str.starts_with('.') || name_str == "__MACOSX" {
            continue;
        }
        if entry.file_type()?.is_dir() {
            subdirs.push(entry.path());
        }
    }
    if subdirs.len() == 1 && subdirs[0].join(marker).is_file() {
        return Ok(subdirs.remove(0));
    }
    Err(Error::Config(format!(
        "plugin archive does not contain {marker} at its root"
    )))
}

fn commit_staged_plugin(
    installed_root: &Path,
    staged_root: &Path,
    plugin_id: &str,
    existing: &[super::catalog::StaticPluginInfo],
) -> Result<()> {
    // Reuse existing directory if this plugin ID is already installed inside installed_root
    // (for example, updating built-in `codex-auth` keeps its directory name).
    let canonical_root = installed_root.canonicalize()?;
    let target_dir = existing
        .iter()
        .find(|info| {
            info.manifest.id == plugin_id
                && info
                    .directory
                    .canonicalize()
                    .is_ok_and(|dir| dir.starts_with(&canonical_root))
        })
        .map(|info| info.directory.clone())
        .unwrap_or_else(|| installed_root.join(safe_dir_name(plugin_id)));

    let backup = installed_root.join(format!(".backup-{}", uuid::Uuid::new_v4()));
    let had_existing = target_dir.exists();
    if had_existing {
        fs::rename(&target_dir, &backup)?;
    }
    if let Err(error) = fs::rename(staged_root, &target_dir) {
        if had_existing {
            let _ = fs::rename(&backup, &target_dir);
        }
        return Err(error.into());
    }
    if had_existing {
        let _ = fs::remove_dir_all(&backup);
    }
    Ok(())
}

fn safe_dir_name(plugin_id: &str) -> String {
    plugin_id
        .chars()
        .map(|ch| {
            if ch.is_ascii_alphanumeric() || matches!(ch, '-' | '_' | '.') {
                ch
            } else {
                '-'
            }
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::{routing::get, Router};
    use flate2::{write::GzEncoder, Compression};
    use std::io::Write;
    use tokio::net::TcpListener;

    fn build_test_zip(files: &[(&str, &[u8])]) -> Vec<u8> {
        let mut cursor = Cursor::new(Vec::new());
        {
            let mut writer = zip::ZipWriter::new(&mut cursor);
            let options = zip::write::SimpleFileOptions::default();
            for (name, content) in files {
                writer.start_file(*name, options).unwrap();
                writer.write_all(content).unwrap();
            }
            writer.finish().unwrap();
        }
        cursor.into_inner()
    }

    fn build_test_tgz(files: &[(&str, &[u8])]) -> Vec<u8> {
        let encoder = GzEncoder::new(Vec::new(), Compression::default());
        let mut builder = tar::Builder::new(encoder);
        for (name, content) in files {
            let mut header = tar::Header::new_gnu();
            header.set_size(content.len() as u64);
            header.set_mode(0o644);
            header.set_cksum();
            builder.append_data(&mut header, *name, *content).unwrap();
        }
        builder.into_inner().unwrap().finish().unwrap()
    }

    #[test]
    fn rejects_zip_slip_paths() {
        let bytes = build_test_zip(&[("../escape.txt", b"evil")]);
        let dir = tempfile::tempdir().unwrap();
        assert!(extract_zip_safely(&bytes, dir.path()).is_err());
    }

    #[tokio::test]
    async fn fetches_dual_source_catalog_and_filters_middleware() {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let base = format!("http://{addr}");

        let app = Router::new()
            .route(
                "/custom.json",
                get(move || async move {
                    axum::Json(serde_json::json!({
                        "schemaVersion": 1,
                        "plugins": [{
                            "id": "my.custom-plugin",
                            "name": "My Custom Plugin",
                            "version": "1.2.0",
                            "description": "Private plugin",
                            "downloadUrl": format!("{base}/custom.zip")
                        }]
                    }))
                }),
            )
            .route(
                "/community.json",
                get(|| async {
                    axum::Json(serde_json::json!({
                        "version": 1,
                        "plugins": [
                            {
                                "package": "magpie-squeeze",
                                "name": "Squeeze",
                                "kind": "middleware"
                            },
                            {
                                "package": "@magpie-community/opencode-kiro-auth",
                                "name": "Kiro",
                                "providers": ["kiro"],
                                "summary": { "en": "Kiro provider", "zh": "Kiro 提供商" }
                            }
                        ]
                    }))
                }),
            );
        tokio::spawn(async move {
            axum::serve(listener, app).await.unwrap();
        });

        let client = reqwest::Client::new();
        let mut installed = HashMap::new();
        installed.insert("my.custom-plugin".to_owned(), "1.0.0".to_owned());
        let catalog = fetch_catalog_with_client(
            &client,
            &[format!("http://{addr}/custom.json")],
            Some(&format!("http://{addr}/community.json")),
            &installed,
            &[],
        )
        .await
        .unwrap();

        assert!(catalog.errors.is_empty());
        // 5 bundled official plugins + 1 custom + 1 community (middleware filtered out)
        assert_eq!(catalog.items.len(), 7);
        assert_eq!(
            catalog
                .items
                .iter()
                .filter(|item| item.source == PluginSourceKind::Builtin)
                .count(),
            5
        );
        let custom = catalog
            .items
            .iter()
            .find(|item| item.id == "my.custom-plugin")
            .unwrap();
        assert_eq!(custom.status, RemotePluginInstallStatus::UpdateAvailable);
        let community = catalog
            .items
            .iter()
            .find(|item| item.id == "community.opencode-kiro-auth")
            .unwrap();
        assert_eq!(community.kind, PluginKind::Opencode);
        assert_eq!(community.status, RemotePluginInstallStatus::NotInstalled);
    }

    #[tokio::test]
    async fn installs_custom_zip_with_sha256_and_community_tgz_with_shasum() {
        let zip_bytes = build_test_zip(&[
            (
                "my-plugin/plugin.json",
                br#"{"apiVersion":1,"id":"demo.custom","name":"Demo Custom","version":"1.0.0","icon":"icon.svg","entry":"main.ts"}"#,
            ),
            ("my-plugin/main.ts", b"export {};"),
            ("my-plugin/icon.svg", b"<svg xmlns='http://www.w3.org/2000/svg'/>"),
        ]);
        let zip_sha256 = hex::encode(Sha256::digest(&zip_bytes));

        let tgz_bytes = build_test_tgz(&[
            (
                "package/package.json",
                br#"{"name":"@magpie-community/opencode-demo-auth","version":"0.3.1","main":"./opencode.mjs"}"#,
            ),
            ("package/opencode.mjs", b"export async function DemoAuth() { return {}; }"),
        ]);
        let tgz_shasum = hex::encode(Sha1::digest(&tgz_bytes));

        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let zip_clone = zip_bytes.clone();
        let tgz_clone = tgz_bytes.clone();
        let shasum_clone = tgz_shasum.clone();

        let app = Router::new()
            .route(
                "/demo.zip",
                get(move || {
                    let body = zip_clone.clone();
                    async move { body }
                }),
            )
            .route(
                "/@magpie-community%2fopencode-demo-auth/latest",
                get(move || {
                    let shasum = shasum_clone.clone();
                    async move {
                        axum::Json(serde_json::json!({
                            "version": "0.3.1",
                            "dist": {
                                "tarball": format!("http://{addr}/demo.tgz"),
                                "shasum": shasum
                            }
                        }))
                    }
                }),
            )
            .route(
                "/demo.tgz",
                get(move || {
                    let body = tgz_clone.clone();
                    async move { body }
                }),
            );
        tokio::spawn(async move {
            axum::serve(listener, app).await.unwrap();
        });

        let temp = tempfile::tempdir().unwrap();
        let installed_root = temp.path().join("installed");
        fs::create_dir_all(&installed_root).unwrap();
        let client = reqwest::Client::new();

        // Wrong SHA-256 must fail.
        let bad = stage_custom_zip(
            &client,
            &installed_root,
            "2.0.0",
            InstallRemotePluginInput {
                source: PluginSourceKind::Custom,
                task_id: None,
                id: Some("demo.custom".into()),
                name: Some("Demo Custom".into()),
                package_name: None,
                download_url: Some(format!("http://{addr}/demo.zip")),
                sha256: Some("0000".into()),
                icon_url: None,
                registry_url: None,
            },
            None,
        )
        .await;
        assert!(bad.is_err());

        // Valid SHA-256 installs cleanly.
        let staged_custom = stage_custom_zip(
            &client,
            &installed_root,
            "2.0.0",
            InstallRemotePluginInput {
                source: PluginSourceKind::Custom,
                task_id: None,
                id: Some("demo.custom".into()),
                name: Some("Demo Custom".into()),
                package_name: None,
                download_url: Some(format!("http://{addr}/demo.zip")),
                sha256: Some(zip_sha256),
                icon_url: None,
                registry_url: Some(format!("http://{addr}/custom.json")),
            },
            None,
        )
        .await
        .unwrap();
        commit_staged_plugin(
            &installed_root,
            &staged_custom.plugin_root,
            &staged_custom.result.plugin_id,
            &[],
        )
        .unwrap();
        let _ = fs::remove_dir_all(&staged_custom.staging_dir);
        let installed_custom = staged_custom.result;
        assert_eq!(installed_custom.plugin_id, "demo.custom");
        assert!(installed_root.join("demo.custom/plugin.json").is_file());
        assert!(installed_root
            .join("demo.custom/.crbyok-source.json")
            .is_file());

        // Community npm .tgz installs cleanly with shasum verification.
        let npm_base = format!("http://{addr}");
        let staged_community = stage_community_opencode(
            &client,
            &installed_root,
            InstallRemotePluginInput {
                source: PluginSourceKind::Community,
                task_id: None,
                id: None,
                name: Some("Demo Community".into()),
                package_name: Some("@magpie-community/opencode-demo-auth".into()),
                download_url: None,
                sha256: None,
                icon_url: None,
                registry_url: Some(format!("http://{addr}/community.json")),
            },
            &[npm_base.as_str()],
            None,
        )
        .await
        .unwrap();
        commit_staged_plugin(
            &installed_root,
            &staged_community.plugin_root,
            &staged_community.result.plugin_id,
            &[],
        )
        .unwrap();
        let _ = fs::remove_dir_all(&staged_community.staging_dir);
        let installed_community = staged_community.result;
        assert_eq!(
            installed_community.plugin_id,
            "community.opencode-demo-auth"
        );
        assert_eq!(installed_community.version, "0.3.1");
        assert!(installed_root
            .join("community.opencode-demo-auth/opencode.mjs")
            .is_file());
    }

    #[tokio::test]
    async fn parses_github_spec_and_installs_local_directory() {
        assert_eq!(
            parse_github_spec("github:owner/repo"),
            Some(GithubSpec {
                owner: "owner".into(),
                repo: "repo".into(),
                git_ref: "HEAD".into(),
                subpath: None,
            })
        );
        assert_eq!(
            parse_github_spec("github:magpie-community/plugins#main/packages/gumloop"),
            Some(GithubSpec {
                owner: "magpie-community".into(),
                repo: "plugins".into(),
                git_ref: "main".into(),
                subpath: Some("packages/gumloop".into()),
            })
        );
        assert_eq!(
            parse_github_spec("https://github.com/owner/repo/tree/v1.0/plugin"),
            Some(GithubSpec {
                owner: "owner".into(),
                repo: "repo".into(),
                git_ref: "v1.0".into(),
                subpath: Some("plugin".into()),
            })
        );
        assert!(is_local_path_spec("/tmp/my-plugin"));
        assert!(is_local_path_spec("~/plugins/demo"));
        assert!(!is_local_path_spec("@magpie-community/opencode-v0-auth"));

        let temp = tempfile::tempdir().unwrap();
        let src_dir = temp.path().join("local-opencode");
        fs::create_dir_all(&src_dir).unwrap();
        fs::write(
            src_dir.join("package.json"),
            r#"{"name":"local-demo-plugin","version":"0.2.0","main":"./index.mjs"}"#,
        )
        .unwrap();
        fs::write(
            src_dir.join("index.mjs"),
            "export default async function() { return {}; }",
        )
        .unwrap();

        let installed_root = temp.path().join("installed");
        fs::create_dir_all(&installed_root).unwrap();
        let staged = stage_from_local_path(
            &installed_root,
            "2.0.0",
            src_dir.to_str().unwrap(),
            InstallRemotePluginInput {
                source: PluginSourceKind::Community,
                task_id: None,
                id: None,
                name: None,
                package_name: None,
                download_url: Some(src_dir.to_string_lossy().into_owned()),
                sha256: None,
                icon_url: None,
                registry_url: None,
            },
            None,
        )
        .await
        .unwrap();
        commit_staged_plugin(
            &installed_root,
            &staged.plugin_root,
            &staged.result.plugin_id,
            &[],
        )
        .unwrap();
        let _ = fs::remove_dir_all(&staged.staging_dir);
        let result = staged.result;
        assert_eq!(result.plugin_id, "community.local-demo-plugin");
        assert_eq!(result.version, "0.2.0");
        assert!(installed_root
            .join("community.local-demo-plugin/index.mjs")
            .is_file());
    }

    #[tokio::test]
    async fn detects_updates_via_dist_fallback_and_direct_npm_metadata() {
        let app = Router::new()
            .route(
                "/main/registry.json",
                get(|| async {
                    axum::Json(serde_json::json!({
                        "plugins": [{
                            "package": "@demo/dist-only",
                            "name": "Dist Only",
                            "providers": ["demo"]
                        }]
                    }))
                }),
            )
            .route(
                "/dist/index.json",
                get(|| async {
                    axum::Json(serde_json::json!({
                        "packages": {
                            "@demo/dist-only": {
                                "latest": "1.2.0",
                                "versions": {
                                    "1.2.0": { "file": "dist-only-1.2.0.tgz" }
                                }
                            }
                        }
                    }))
                }),
            )
            .route(
                "/npm/direct-npm-plugin/latest",
                get(|| async {
                    axum::Json(serde_json::json!({
                        "version": "2.0.0",
                        "dist": { "tarball": "https://example.com/direct-2.0.0.tgz" }
                    }))
                }),
            );

        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let server = tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
        let client = reqwest::Client::new();

        // 1. Community plugin falls back to dist/index.json when npm registries are unavailable.
        let mut installed = HashMap::new();
        installed.insert(community_plugin_id("@demo/dist-only"), "1.0.0".to_owned());
        let catalog = fetch_catalog_with_client(
            &client,
            &[],
            Some(&format!("http://{addr}/main/registry.json")),
            &installed,
            &[],
        )
        .await
        .unwrap();
        let dist_item = catalog
            .items
            .iter()
            .find(|item| item.package_name.as_deref() == Some("@demo/dist-only"))
            .unwrap();
        assert_eq!(dist_item.version.as_deref(), Some("1.2.0"));
        assert_eq!(dist_item.status, RemotePluginInstallStatus::UpdateAvailable);

        // 2. Direct-installed npm plugin outside community registry is checked via npm.
        let temp = tempfile::tempdir().unwrap();
        let dir = temp.path().join("community.direct-npm-plugin");
        fs::create_dir_all(&dir).unwrap();
        PluginSourceMeta {
            source: PluginSourceKind::Community,
            kind: PluginKind::Opencode,
            package_name: Some("direct-npm-plugin".to_owned()),
            display_name: Some("Direct NPM".to_owned()),
            registry_url: None,
            icon_url: None,
        }
        .write(&dir)
        .unwrap();
        let info = super::super::catalog::StaticPluginInfo {
            directory: dir,
            manifest: PluginManifest {
                api_version: super::super::manifest::PLUGIN_API_VERSION,
                id: "community.direct-npm-plugin".to_owned(),
                name: "Direct NPM".to_owned(),
                version: "1.0.0".to_owned(),
                author: None,
                min_app_version: None,
                icon: String::new(),
                entry: "index.mjs".to_owned(),
                permissions: Default::default(),
            },
            icon: String::new(),
            kind: PluginKind::Opencode,
            source: PluginSourceKind::Community,
            can_uninstall: true,
        };
        let npm_base = format!("http://{addr}/npm");
        let direct_updates = check_direct_installed_updates(
            &client,
            &[info],
            &std::collections::HashSet::new(),
            &[npm_base.as_str()],
        )
        .await;
        assert_eq!(direct_updates.len(), 1);
        assert_eq!(direct_updates[0].id, "community.direct-npm-plugin");
        assert_eq!(direct_updates[0].version.as_deref(), Some("2.0.0"));
        assert_eq!(
            direct_updates[0].status,
            RemotePluginInstallStatus::UpdateAvailable
        );

        server.abort();
    }

    #[tokio::test]
    async fn stages_multiple_plugins_concurrently_without_interfering() {
        let zip_a = build_test_zip(&[
            (
                "plugin-a/plugin.json",
                br#"{"apiVersion":1,"id":"demo.alpha","name":"Alpha","version":"1.0.0","icon":"icon.svg","entry":"main.ts"}"#,
            ),
            ("plugin-a/icon.svg", b"<svg/>"),
            ("plugin-a/main.ts", b"export default {};"),
        ]);
        let zip_b = build_test_zip(&[
            (
                "plugin-b/plugin.json",
                br#"{"apiVersion":1,"id":"demo.beta","name":"Beta","version":"1.0.0","icon":"icon.svg","entry":"main.ts"}"#,
            ),
            ("plugin-b/icon.svg", b"<svg/>"),
            ("plugin-b/main.ts", b"export default {};"),
        ]);
        let barrier = std::sync::Arc::new(tokio::sync::Barrier::new(2));
        let barrier_a = barrier.clone();
        let barrier_b = barrier.clone();
        let app = Router::new()
            .route(
                "/alpha.zip",
                get(move || {
                    let bytes = zip_a.clone();
                    let barrier = barrier_a.clone();
                    async move {
                        // Both downloads must arrive concurrently to pass the barrier.
                        barrier.wait().await;
                        bytes
                    }
                }),
            )
            .route(
                "/beta.zip",
                get(move || {
                    let bytes = zip_b.clone();
                    let barrier = barrier_b.clone();
                    async move {
                        barrier.wait().await;
                        bytes
                    }
                }),
            );
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let server = tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });

        let temp = tempfile::tempdir().unwrap();
        let installed_root = temp.path().join("installed");
        fs::create_dir_all(&installed_root).unwrap();
        let client = reqwest::Client::new();

        let (res_a, res_b) = tokio::time::timeout(Duration::from_secs(5), async {
            tokio::join!(
                stage_custom_zip(
                    &client,
                    &installed_root,
                    "2.0.0",
                    InstallRemotePluginInput {
                        source: PluginSourceKind::Custom,
                        task_id: Some("task-a".into()),
                        id: Some("demo.alpha".into()),
                        name: Some("Alpha".into()),
                        package_name: None,
                        download_url: Some(format!("http://{addr}/alpha.zip")),
                        sha256: None,
                        icon_url: None,
                        registry_url: None,
                    },
                    None,
                ),
                stage_custom_zip(
                    &client,
                    &installed_root,
                    "2.0.0",
                    InstallRemotePluginInput {
                        source: PluginSourceKind::Custom,
                        task_id: Some("task-b".into()),
                        id: Some("demo.beta".into()),
                        name: Some("Beta".into()),
                        package_name: None,
                        download_url: Some(format!("http://{addr}/beta.zip")),
                        sha256: None,
                        icon_url: None,
                        registry_url: None,
                    },
                    None,
                ),
            )
        })
        .await
        .expect("both downloads must proceed concurrently past the barrier");

        let staged_a = res_a.unwrap();
        let staged_b = res_b.unwrap();
        assert_eq!(staged_a.result.plugin_id, "demo.alpha");
        assert_eq!(staged_b.result.plugin_id, "demo.beta");
        commit_staged_plugin(&installed_root, &staged_a.plugin_root, "demo.alpha", &[]).unwrap();
        commit_staged_plugin(&installed_root, &staged_b.plugin_root, "demo.beta", &[]).unwrap();
        let _ = fs::remove_dir_all(&staged_a.staging_dir);
        let _ = fs::remove_dir_all(&staged_b.staging_dir);
        assert!(installed_root.join("demo.alpha/plugin.json").is_file());
        assert!(installed_root.join("demo.beta/plugin.json").is_file());
        server.abort();
    }
}
