//! Reversible Claude Desktop Chinese localization orchestration.
//!
//! Downloads and caches the MIT-licensed `javaht/claude-desktop-zh-cn` release
//! bundle on demand inside CR BYOK's rebuildable cache directory, inspects the
//! local Claude Desktop installation, and runs the platform-native patch /
//! restore engine in a single-instance background job with streaming log tail.
mod update;

use std::{
    fs,
    io::{self, BufRead, BufReader, Cursor, Write},
    path::{Component, Path, PathBuf},
    process::{Command, Stdio},
    sync::Arc,
    time::{Duration, SystemTime, UNIX_EPOCH},
};

use control_api::{
    ClaudeDesktopLocalizationAction, ClaudeDesktopLocalizationJob,
    ClaudeDesktopLocalizationLanguage, ClaudeDesktopLocalizationPhase,
    ClaudeDesktopLocalizationState, ClaudeDesktopLocalizationStatus,
    ClaudeDesktopLocalizationUpdate, InstallClaudeDesktopLocalizationRequest,
};
use parking_lot::Mutex;
use serde::Deserialize;
use serde_json::Value;

use crate::{
    config,
    network::NetworkClients,
    storage::{ClaudeDesktopLocalizationSettings, Store},
    Error, Result,
};

use super::detect;

pub(crate) const SOURCE_REPO: &str = "javaht/claude-desktop-zh-cn";
const LATEST_RELEASE_API_URL: &str =
    "https://api.github.com/repos/javaht/claude-desktop-zh-cn/releases/latest";
const CACHE_SUBDIR: &str = "claude-desktop-l10n";
const DOWNLOAD_TIMEOUT: Duration = Duration::from_secs(180);
const MAX_JOB_LOGS: usize = 80;

#[derive(Clone)]
pub(crate) struct ClaudeDesktopL10nManager {
    store: Store,
    clients: NetworkClients,
    job: Arc<Mutex<Option<ClaudeDesktopLocalizationJob>>>,
}

#[derive(Debug, Clone)]
struct ProbeInfo {
    supported: bool,
    installed: bool,
    app_path: Option<PathBuf>,
    app_version: Option<String>,
    patched_on_disk: bool,
    has_backup: bool,
    disk_language: Option<ClaudeDesktopLocalizationLanguage>,
    cached_patch_version: Option<String>,
}

#[derive(Debug, Deserialize)]
struct GithubRelease {
    tag_name: String,
    #[serde(default)]
    zipball_url: Option<String>,
    #[serde(default)]
    tarball_url: Option<String>,
}

#[derive(Debug, Deserialize)]
struct PackReleaseMeta {
    release: String,
}

impl ClaudeDesktopL10nManager {
    pub(crate) fn new(store: Store, clients: NetworkClients) -> Self {
        Self {
            store,
            clients,
            job: Arc::new(Mutex::new(None)),
        }
    }

    pub(crate) async fn status(
        &self,
        force_refresh: bool,
    ) -> Result<ClaudeDesktopLocalizationStatus> {
        let settings = self.store.claude_desktop_l10n_settings().await?;
        let probe = tokio::task::spawn_blocking(move || probe_host(force_refresh))
            .await
            .map_err(|error| Error::Store(format!("Claude Desktop l10n probe failed: {error}")))?;
        let job = self.job.lock().clone();
        Ok(build_status(probe, settings, job))
    }

    pub(crate) async fn check_update(&self) -> Result<ClaudeDesktopLocalizationUpdate> {
        let status = self.status(true).await?;
        let current = update::applied_version(&status).map_err(Error::Config)?;
        let release = self.latest_release().await?;
        update::compare_release(current, &release.tag_name).map_err(Error::Config)
    }

    pub(crate) async fn start_install(
        &self,
        request: InstallClaudeDesktopLocalizationRequest,
    ) -> Result<ClaudeDesktopLocalizationStatus> {
        if !is_supported_platform() {
            return Err(Error::Config("当前平台暂不支持 Claude Desktop 汉化".into()));
        }
        // Only install the exact release the user confirmed. Recheck before reserving a job.
        let release = if request.update_version.is_some() {
            Some(self.latest_release().await?)
        } else {
            None
        };
        let probe = tokio::task::spawn_blocking(|| probe_host(true))
            .await
            .map_err(|error| Error::Store(format!("Claude Desktop l10n probe failed: {error}")))?;
        if !probe.installed {
            return Err(Error::Config("未检测到本机已安装的 Claude Desktop".into()));
        }

        let settings = self.store.claude_desktop_l10n_settings().await?;
        let status = build_status(probe.clone(), settings, None);
        update::validate_install(
            &status,
            &request,
            release.as_ref().map(|r| r.tag_name.as_str()),
        )
        .map_err(Error::Config)?;

        let job = ClaudeDesktopLocalizationJob {
            action: ClaudeDesktopLocalizationAction::Install,
            phase: ClaudeDesktopLocalizationPhase::Downloading,
            running: true,
            language: Some(request.language),
            error: None,
            logs: vec![format!(
                "开始准备 Claude Desktop 汉化（{}）",
                request.language.as_str()
            )],
            started_at_ms: now_ms(),
            finished_at_ms: None,
        };
        {
            let mut guard = self.job.lock();
            if guard.as_ref().is_some_and(|existing| existing.running) {
                return Err(Error::Config(
                    "已有正在进行的 Claude Desktop 汉化或还原任务，请等待完成".into(),
                ));
            }
            *guard = Some(job);
        }

        let manager = self.clone();
        tokio::spawn(async move {
            manager.run_install_job(request, probe, release).await;
        });

        self.status(false).await
    }

    pub(crate) async fn start_restore(&self) -> Result<ClaudeDesktopLocalizationStatus> {
        if !is_supported_platform() {
            return Err(Error::Config(
                "当前平台暂不支持 Claude Desktop 汉化还原".into(),
            ));
        }
        let probe = tokio::task::spawn_blocking(|| probe_host(true))
            .await
            .map_err(|error| Error::Store(format!("Claude Desktop l10n probe failed: {error}")))?;
        if !probe.installed {
            return Err(Error::Config("未检测到本机已安装的 Claude Desktop".into()));
        }

        let job = ClaudeDesktopLocalizationJob {
            action: ClaudeDesktopLocalizationAction::Restore,
            phase: ClaudeDesktopLocalizationPhase::Restoring,
            running: true,
            language: None,
            error: None,
            logs: vec!["开始从备份还原 Claude Desktop 官方英文版".into()],
            started_at_ms: now_ms(),
            finished_at_ms: None,
        };
        {
            let mut guard = self.job.lock();
            if guard.as_ref().is_some_and(|existing| existing.running) {
                return Err(Error::Config(
                    "已有正在进行的 Claude Desktop 汉化或还原任务，请等待完成".into(),
                ));
            }
            *guard = Some(job);
        }

        let manager = self.clone();
        tokio::spawn(async move {
            manager.run_restore_job(probe).await;
        });

        self.status(false).await
    }

    fn update_job(&self, update: impl FnOnce(&mut ClaudeDesktopLocalizationJob)) {
        if let Some(job) = self.job.lock().as_mut() {
            update(job);
        }
    }

    fn push_log(&self, line: impl Into<String>) {
        let line = line.into();
        let trimmed = line.trim();
        if trimmed.is_empty() {
            return;
        }
        let sanitized: String = trimmed.chars().take(400).collect();
        self.update_job(|job| {
            if job.logs.len() >= MAX_JOB_LOGS {
                let overflow = job.logs.len() + 1 - MAX_JOB_LOGS;
                job.logs.drain(0..overflow);
            }
            job.logs.push(sanitized);
        });
    }

    fn finish_error(&self, error: impl std::fmt::Display) {
        let message = error.to_string();
        tracing::warn!(error = %message, "Claude Desktop localization job failed");
        self.push_log(format!("错误: {message}"));
        self.update_job(|job| {
            job.phase = ClaudeDesktopLocalizationPhase::Failed;
            job.running = false;
            job.error = Some(message);
            job.finished_at_ms = Some(now_ms());
        });
    }

    fn finish_success(&self, summary: impl Into<String>) {
        self.push_log(summary);
        self.update_job(|job| {
            job.phase = ClaudeDesktopLocalizationPhase::Completed;
            job.running = false;
            job.error = None;
            job.finished_at_ms = Some(now_ms());
        });
    }

    async fn run_install_job(
        &self,
        request: InstallClaudeDesktopLocalizationRequest,
        probe: ProbeInfo,
        release: Option<GithubRelease>,
    ) {
        let pack = match self.ensure_pack(release).await {
            Ok(pack) => pack,
            Err(error) => {
                self.finish_error(error);
                return;
            }
        };

        self.update_job(|job| job.phase = ClaudeDesktopLocalizationPhase::Patching);
        let manager = self.clone();
        let pack_dir = pack.dir.clone();
        let app_path = probe.app_path.clone();
        let exec_result = tokio::task::spawn_blocking(move || {
            execute_install(
                &pack_dir,
                app_path.as_deref(),
                request.language,
                request.allow_take_ownership,
                |line| manager.push_log(line),
            )
        })
        .await;

        match exec_result {
            Ok(Ok(())) => {}
            Ok(Err(error)) => {
                self.finish_error(error);
                return;
            }
            Err(error) => {
                self.finish_error(format!("汉化任务执行异常: {error}"));
                return;
            }
        }

        self.update_job(|job| job.phase = ClaudeDesktopLocalizationPhase::Verifying);
        let refreshed = tokio::task::spawn_blocking(|| probe_host(true)).await.ok();
        let app_version = refreshed
            .as_ref()
            .and_then(|item| item.app_version.clone())
            .or(probe.app_version);

        let settings = ClaudeDesktopLocalizationSettings {
            applied_language: Some(request.language),
            applied_patch_version: Some(pack.version.clone()),
            applied_app_version: app_version,
            cached_patch_version: Some(pack.version.clone()),
        };
        if let Err(error) = self.store.set_claude_desktop_l10n_settings(settings).await {
            self.finish_error(format!("汉化已写入，但保存状态失败: {error}"));
            return;
        }

        self.finish_success(format!(
            "Claude Desktop 汉化完成（{} · v{}），应用已重新启动",
            request.language.as_str(),
            pack.version
        ));
    }

    async fn run_restore_job(&self, probe: ProbeInfo) {
        let pack = match self.ensure_pack(None).await {
            Ok(pack) => pack,
            Err(error) => {
                self.finish_error(error);
                return;
            }
        };

        self.update_job(|job| job.phase = ClaudeDesktopLocalizationPhase::Restoring);
        let manager = self.clone();
        let pack_dir = pack.dir.clone();
        let app_path = probe.app_path.clone();
        let exec_result = tokio::task::spawn_blocking(move || {
            execute_restore(&pack_dir, app_path.as_deref(), |line| {
                manager.push_log(line)
            })
        })
        .await;

        match exec_result {
            Ok(Ok(())) => {}
            Ok(Err(error)) => {
                self.finish_error(error);
                return;
            }
            Err(error) => {
                self.finish_error(format!("还原任务执行异常: {error}"));
                return;
            }
        }

        self.update_job(|job| job.phase = ClaudeDesktopLocalizationPhase::Verifying);
        let settings = ClaudeDesktopLocalizationSettings {
            applied_language: None,
            applied_patch_version: None,
            applied_app_version: None,
            cached_patch_version: Some(pack.version),
        };
        if let Err(error) = self.store.set_claude_desktop_l10n_settings(settings).await {
            self.finish_error(format!("备份已还原，但清理状态失败: {error}"));
            return;
        }
        self.finish_success("Claude Desktop 已从原始备份恢复为官方英文版");
    }

    async fn latest_release(&self) -> Result<GithubRelease> {
        let client = self
            .clients
            .provider_client(Duration::from_secs(15))
            .await?;
        let release: GithubRelease = client
            .get(LATEST_RELEASE_API_URL)
            .header(reqwest::header::USER_AGENT, "CR-BYOK")
            .header(reqwest::header::ACCEPT, "application/vnd.github+json")
            .send()
            .await
            .map_err(|error| {
                Error::Config(format!(
                    "无法连接 GitHub 获取汉化包信息，请检查网络或代理设置: {error}"
                ))
            })?
            .error_for_status()
            .map_err(|error| Error::Config(format!("获取汉化包版本失败: {error}")))?
            .json()
            .await
            .map_err(|error| Error::Config(format!("解析汉化包版本信息失败: {error}")))?;
        Ok(release)
    }

    async fn ensure_pack(&self, checked: Option<GithubRelease>) -> Result<CachedPack> {
        let release = if let Some(release) = checked {
            release
        } else if let Some(existing) = find_latest_cached_pack()? {
            self.push_log(format!("复用本地缓存语言包 v{}", existing.version));
            return Ok(existing);
        } else {
            self.update_job(|job| job.phase = ClaudeDesktopLocalizationPhase::Downloading);
            self.push_log(format!("正在查询 {SOURCE_REPO} 最新语言包版本…"));
            self.latest_release().await?
        };
        let version = update::parse_version(&release.tag_name)
            .map_err(Error::Config)?
            .to_string();
        let target_dir = pack_cache_root()?.join(&version);
        if is_valid_pack_dir(&target_dir) {
            self.push_log(format!("本地已存在最新版语言包 v{version}，跳过下载"));
            return Ok(CachedPack {
                version,
                dir: target_dir,
            });
        }

        let download_url = release
            .zipball_url
            .or(release.tarball_url)
            .ok_or_else(|| Error::Config("汉化包发布记录缺少下载地址".into()))?;
        let is_zip = download_url.contains("zipball") || download_url.ends_with(".zip");
        self.push_log(format!("正在下载语言包 v{version}…"));
        let client = self.clients.provider_client(DOWNLOAD_TIMEOUT).await?;
        let bytes = client
            .get(&download_url)
            .header(reqwest::header::USER_AGENT, "CR-BYOK")
            .send()
            .await
            .map_err(|error| Error::Config(format!("下载语言包失败: {error}")))?
            .error_for_status()
            .map_err(|error| Error::Config(format!("下载语言包失败: {error}")))?
            .bytes()
            .await
            .map_err(|error| Error::Config(format!("读取语言包内容失败: {error}")))?;

        self.update_job(|job| job.phase = ClaudeDesktopLocalizationPhase::Extracting);
        self.push_log(format!(
            "下载完成（{:.1} MB），正在校验并解压…",
            bytes.len() as f64 / (1024.0 * 1024.0)
        ));

        let target_dir_clone = target_dir.clone();
        let version_clone = version.clone();
        tokio::task::spawn_blocking(move || {
            extract_pack_archive(&bytes, is_zip, &target_dir_clone)?;
            if !is_valid_pack_dir(&target_dir_clone) {
                let _ = fs::remove_dir_all(&target_dir_clone);
                return Err(Error::Config(format!(
                    "解压后的语言包 v{version_clone} 缺少必要脚本或资源文件"
                )));
            }
            prune_old_cached_packs(&target_dir_clone);
            Ok::<_, Error>(())
        })
        .await
        .map_err(|error| Error::Store(format!("解压语言包任务失败: {error}")))??;

        let mut settings = self.store.claude_desktop_l10n_settings().await?;
        settings.cached_patch_version = Some(version.clone());
        let _ = self.store.set_claude_desktop_l10n_settings(settings).await;

        Ok(CachedPack {
            version,
            dir: target_dir,
        })
    }
}

#[derive(Debug, Clone)]
struct CachedPack {
    version: String,
    dir: PathBuf,
}

fn is_supported_platform() -> bool {
    cfg!(any(
        target_os = "macos",
        target_os = "windows",
        target_os = "linux"
    ))
}

fn now_ms() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|duration| duration.as_millis() as i64)
        .unwrap_or(0)
}

fn pack_cache_root() -> Result<PathBuf> {
    Ok(config::cache_dir()?.join(CACHE_SUBDIR))
}

fn is_valid_pack_dir(dir: &Path) -> bool {
    dir.join("resources/manifest.json").is_file()
        && dir.join("resources/frontend-zh-CN.json").is_file()
        && dir.join("scripts/patch_claude_zh_cn.py").is_file()
        && dir.join("scripts/install_windows.ps1").is_file()
        && dir.join("scripts/install_linux.sh").is_file()
}

fn find_latest_cached_pack() -> Result<Option<CachedPack>> {
    let root = pack_cache_root()?;
    let Ok(entries) = fs::read_dir(&root) else {
        return Ok(None);
    };
    let mut best: Option<(SystemTime, CachedPack)> = None;
    for entry in entries.flatten() {
        let path = entry.path();
        if !path.is_dir() || !is_valid_pack_dir(&path) {
            continue;
        }
        let version = fs::read_to_string(path.join("resources/release.json"))
            .ok()
            .and_then(|raw| serde_json::from_str::<PackReleaseMeta>(&raw).ok())
            .map(|meta| meta.release)
            .or_else(|| {
                path.file_name()
                    .and_then(|name| name.to_str())
                    .map(str::to_owned)
            })
            .unwrap_or_default();
        if version.is_empty() {
            continue;
        }
        let modified = fs::metadata(&path)
            .and_then(|meta| meta.modified())
            .unwrap_or(UNIX_EPOCH);
        if best.as_ref().is_none_or(|(prev, _)| modified > *prev) {
            best = Some((modified, CachedPack { version, dir: path }));
        }
    }
    Ok(best.map(|(_, pack)| pack))
}

fn prune_old_cached_packs(keep: &Path) {
    let Some(parent) = keep.parent() else {
        return;
    };
    let Ok(entries) = fs::read_dir(parent) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        if path != keep && path.is_dir() {
            let _ = fs::remove_dir_all(path);
        }
    }
}

/// Safely extracts a GitHub zipball or tarball into `target_dir`, stripping the
/// single top-level archive folder and rejecting path traversal or symlinks.
fn extract_pack_archive(bytes: &[u8], is_zip: bool, target_dir: &Path) -> Result<()> {
    let parent = target_dir
        .parent()
        .ok_or_else(|| Error::Config("invalid localization cache path".into()))?;
    fs::create_dir_all(parent)?;
    let staging = tempfile::tempdir_in(parent)?;

    if is_zip {
        extract_zip_safe(bytes, staging.path())?;
    } else {
        extract_targz_safe(bytes, staging.path())?;
    }

    if target_dir.exists() {
        fs::remove_dir_all(target_dir)?;
    }
    fs::rename(staging.keep(), target_dir)?;
    Ok(())
}

fn stripped_safe_relative(path: &Path) -> Result<Option<PathBuf>> {
    let mut components = path.components();
    // Skip GitHub's single top-level directory (`javaht-claude-desktop-zh-cn-<sha>/`).
    let Some(first) = components.next() else {
        return Ok(None);
    };
    if !matches!(first, Component::Normal(_)) {
        return Err(Error::Config(format!(
            "unsafe archive entry path: {}",
            path.display()
        )));
    }
    let mut clean = PathBuf::new();
    for component in components {
        match component {
            Component::Normal(part) => clean.push(part),
            Component::CurDir => {}
            Component::ParentDir | Component::RootDir | Component::Prefix(_) => {
                return Err(Error::Config(format!(
                    "unsafe archive path traversal: {}",
                    path.display()
                )));
            }
        }
    }
    if clean.as_os_str().is_empty() {
        return Ok(None);
    }
    Ok(Some(clean))
}

fn extract_zip_safe(bytes: &[u8], dest: &Path) -> Result<()> {
    let mut archive = zip::ZipArchive::new(Cursor::new(bytes))
        .map_err(|error| Error::Config(format!("无效的 ZIP 归档: {error}")))?;
    for index in 0..archive.len() {
        let mut entry = archive
            .by_index(index)
            .map_err(|error| Error::Config(format!("读取 ZIP 条目失败: {error}")))?;
        if entry.is_symlink() {
            return Err(Error::Config(format!(
                "拒绝包含软链接的语言包条目: {}",
                entry.name()
            )));
        }
        let Some(rel) = stripped_safe_relative(Path::new(entry.name()))? else {
            continue;
        };
        let out_path = dest.join(rel);
        if entry.is_dir() {
            fs::create_dir_all(&out_path)?;
        } else {
            if let Some(parent) = out_path.parent() {
                fs::create_dir_all(parent)?;
            }
            let mut file = fs::File::create(&out_path)?;
            io::copy(&mut entry, &mut file)?;
            #[cfg(unix)]
            if let Some(mode) = entry.unix_mode() {
                use std::os::unix::fs::PermissionsExt;
                let _ = fs::set_permissions(&out_path, fs::Permissions::from_mode(mode & 0o777));
            }
        }
    }
    Ok(())
}

fn extract_targz_safe(bytes: &[u8], dest: &Path) -> Result<()> {
    let decoder = flate2::read::GzDecoder::new(Cursor::new(bytes));
    let mut archive = tar::Archive::new(decoder);
    let entries = archive
        .entries()
        .map_err(|error| Error::Config(format!("无效的 tar.gz 归档: {error}")))?;
    for entry_result in entries {
        let mut entry =
            entry_result.map_err(|error| Error::Config(format!("读取 tar 条目失败: {error}")))?;
        let entry_type = entry.header().entry_type();
        if entry_type.is_symlink() || entry_type.is_hard_link() {
            return Err(Error::Config("拒绝包含软链接或硬链接的语言包条目".into()));
        }
        let raw_path = entry
            .path()
            .map_err(|error| Error::Config(format!("无效的 tar 路径: {error}")))?
            .into_owned();
        let Some(rel) = stripped_safe_relative(&raw_path)? else {
            continue;
        };
        let out_path = dest.join(rel);
        if entry_type.is_dir() {
            fs::create_dir_all(&out_path)?;
        } else if entry_type.is_file() {
            if let Some(parent) = out_path.parent() {
                fs::create_dir_all(parent)?;
            }
            let mut file = fs::File::create(&out_path)?;
            io::copy(&mut entry, &mut file)?;
            #[cfg(unix)]
            if let Ok(mode) = entry.header().mode() {
                use std::os::unix::fs::PermissionsExt;
                let _ = fs::set_permissions(&out_path, fs::Permissions::from_mode(mode & 0o777));
            }
        }
    }
    Ok(())
}

fn parse_locale_language(locale: &str) -> Option<ClaudeDesktopLocalizationLanguage> {
    let lower = locale.trim().to_ascii_lowercase();
    if lower == "zh-cn" || lower == "zh-hans" || lower.starts_with("zh-hans-") {
        Some(ClaudeDesktopLocalizationLanguage::ZhCn)
    } else if lower == "zh-hk" || lower == "zh-hant-hk" {
        Some(ClaudeDesktopLocalizationLanguage::ZhHk)
    } else if lower == "zh-tw" || lower == "zh-hant" || lower.starts_with("zh-hant-") {
        Some(ClaudeDesktopLocalizationLanguage::ZhTw)
    } else {
        None
    }
}

fn read_claude_config_locale() -> Option<ClaudeDesktopLocalizationLanguage> {
    let paths = super::claude_desktop::current_paths().ok()?;
    for dir in [
        paths.threep_config_path.parent(),
        paths.normal_config_path.parent(),
    ]
    .into_iter()
    .flatten()
    {
        let cfg = dir.join("config.json");
        if let Ok(raw) = fs::read_to_string(&cfg) {
            if let Ok(value) = serde_json::from_str::<Value>(&raw) {
                if let Some(locale) = value.get("locale").and_then(Value::as_str) {
                    if let Some(lang) = parse_locale_language(locale) {
                        return Some(lang);
                    }
                }
            }
        }
    }
    None
}

#[cfg(target_os = "macos")]
fn probe_macos_patch_state(app_path: &Path) -> (bool, bool) {
    let has_backup = app_path
        .parent()
        .and_then(|parent| fs::read_dir(parent).ok())
        .is_some_and(|entries| {
            entries.flatten().any(|entry| {
                entry.file_name().to_str().is_some_and(|name| {
                    name.starts_with("Claude.backup-before-zh-CN-") && name.ends_with(".app")
                })
            })
        });

    let codesign_out = Command::new("codesign")
        .args(["-dv", "--verbose=2"])
        .arg(app_path)
        .output()
        .ok();
    let is_adhoc = codesign_out.is_some_and(|output| {
        let combined = format!(
            "{}\n{}",
            String::from_utf8_lossy(&output.stdout),
            String::from_utf8_lossy(&output.stderr)
        );
        combined.contains("Signature=adhoc") || combined.contains("flags=0x2(adhoc)")
    });
    let has_zh_strings = app_path
        .join("Contents/Resources/zh_CN.lproj/Localizable.strings")
        .is_file()
        || app_path
            .join("Contents/Resources/zh-CN.lproj/Localizable.strings")
            .is_file()
        || app_path
            .join("Contents/Resources/zh_TW.lproj/Localizable.strings")
            .is_file()
        || app_path
            .join("Contents/Resources/zh_HK.lproj/Localizable.strings")
            .is_file();

    (is_adhoc && has_zh_strings, has_backup)
}

#[cfg(target_os = "windows")]
fn probe_windows_patch_state() -> (bool, bool) {
    let local = std::env::var_os("LOCALAPPDATA")
        .map(PathBuf::from)
        .or_else(|| dirs::home_dir().map(|home| home.join("AppData/Local")));
    let has_backup = local.as_ref().is_some_and(|dir| {
        let backup_root = dir.join("claude-desktop-zh-cn-backups");
        fs::read_dir(&backup_root)
            .ok()
            .is_some_and(|mut entries| entries.next().is_some())
    });
    let patched = has_backup && read_claude_config_locale().is_some();
    (patched, has_backup)
}

#[cfg(target_os = "linux")]
fn probe_linux_patch_state() -> (bool, bool) {
    let state_root = std::env::var_os("XDG_STATE_HOME")
        .map(PathBuf::from)
        .filter(|path| path.is_absolute())
        .or_else(|| dirs::home_dir().map(|home| home.join(".local/state")))
        .map(|root| root.join("claude-desktop-zh-cn"));
    let has_backup = state_root.as_ref().is_some_and(|dir| {
        fs::read_dir(dir)
            .ok()
            .is_some_and(|mut entries| entries.next().is_some())
    });
    let patched = has_backup && read_claude_config_locale().is_some();
    (patched, has_backup)
}

fn probe_host(force_refresh: bool) -> ProbeInfo {
    let supported = is_supported_platform();
    let cached_patch_version = find_latest_cached_pack()
        .ok()
        .flatten()
        .map(|pack| pack.version);
    if !supported {
        return ProbeInfo {
            supported: false,
            installed: false,
            app_path: None,
            app_version: None,
            patched_on_disk: false,
            has_backup: false,
            disk_language: None,
            cached_patch_version,
        };
    }

    let desktop = detect::detect_claude_code_runtimes(force_refresh)
        .into_iter()
        .find(|runtime| runtime.kind == control_api::ClientRuntimeKind::Desktop);
    let installed = desktop.as_ref().is_some_and(|runtime| runtime.installed);
    let app_path = desktop
        .as_ref()
        .and_then(|runtime| runtime.path.as_deref())
        .map(PathBuf::from);
    let app_version = desktop.and_then(|runtime| runtime.version);
    let disk_language = read_claude_config_locale();

    let (patched_on_disk, has_backup) = if installed {
        #[cfg(target_os = "macos")]
        {
            app_path
                .as_deref()
                .map(probe_macos_patch_state)
                .unwrap_or((false, false))
        }
        #[cfg(target_os = "windows")]
        {
            probe_windows_patch_state()
        }
        #[cfg(target_os = "linux")]
        {
            probe_linux_patch_state()
        }
        #[cfg(not(any(target_os = "macos", target_os = "windows", target_os = "linux")))]
        {
            (false, false)
        }
    } else {
        (false, false)
    };

    ProbeInfo {
        supported,
        installed,
        app_path,
        app_version,
        patched_on_disk,
        has_backup,
        disk_language,
        cached_patch_version,
    }
}

fn build_status(
    probe: ProbeInfo,
    settings: ClaudeDesktopLocalizationSettings,
    job: Option<ClaudeDesktopLocalizationJob>,
) -> ClaudeDesktopLocalizationStatus {
    let is_running = job.as_ref().is_some_and(|item| item.running);
    let state = if !probe.supported {
        ClaudeDesktopLocalizationState::Unsupported
    } else if is_running {
        ClaudeDesktopLocalizationState::Running
    } else if !probe.installed {
        ClaudeDesktopLocalizationState::NotInstalled
    } else if probe.patched_on_disk {
        ClaudeDesktopLocalizationState::Applied
    } else if settings.applied_language.is_some()
        && settings
            .applied_app_version
            .as_deref()
            .zip(probe.app_version.as_deref())
            .is_none_or(|(applied, current)| applied != current)
    {
        // Previously localized, but Claude Desktop auto-update replaced the bundle.
        ClaudeDesktopLocalizationState::Outdated
    } else if settings.applied_language.is_some() {
        ClaudeDesktopLocalizationState::Outdated
    } else {
        ClaudeDesktopLocalizationState::NotApplied
    };

    let applied_language = if matches!(state, ClaudeDesktopLocalizationState::Applied) {
        settings.applied_language.or(probe.disk_language)
    } else {
        settings.applied_language
    };

    ClaudeDesktopLocalizationStatus {
        state,
        supported: probe.supported,
        installed: probe.installed,
        app_path: probe.app_path.map(|path| path.display().to_string()),
        app_version: probe.app_version,
        applied_language,
        applied_patch_version: settings.applied_patch_version,
        applied_app_version: settings.applied_app_version,
        has_backup: probe.has_backup,
        cached_patch_version: probe.cached_patch_version.or(settings.cached_patch_version),
        source_repo: SOURCE_REPO.to_owned(),
        job,
    }
}

fn run_streaming_command(mut command: Command, on_line: &impl Fn(String)) -> Result<()> {
    let mut child = command
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|error| Error::Config(format!("启动汉化脚本失败: {error}")))?;

    let stdout = child.stdout.take();
    let stderr = child.stderr.take();
    let stderr_handle = std::thread::spawn(move || {
        let mut lines = Vec::new();
        if let Some(stderr) = stderr {
            for line in BufReader::new(stderr)
                .lines()
                .map_while(std::result::Result::ok)
            {
                lines.push(line);
            }
        }
        lines
    });

    let mut last_output = String::new();
    if let Some(stdout) = stdout {
        for line in BufReader::new(stdout)
            .lines()
            .map_while(std::result::Result::ok)
        {
            if !line.trim().is_empty() {
                last_output = line.clone();
            }
            on_line(line);
        }
    }

    let stderr_lines = stderr_handle.join().unwrap_or_default();
    for line in &stderr_lines {
        if !line.trim().is_empty() {
            last_output = line.clone();
        }
        on_line(line.clone());
    }

    let status = child
        .wait()
        .map_err(|error| Error::Config(format!("等待汉化脚本退出失败: {error}")))?;
    if !status.success() {
        let detail = if last_output.is_empty() {
            format!("退出码 {}", status.code().unwrap_or(-1))
        } else {
            last_output
        };
        return Err(Error::Config(format!("汉化脚本执行失败: {detail}")));
    }
    Ok(())
}

#[cfg(target_os = "macos")]
fn resolve_macos_python3() -> Result<PathBuf> {
    for candidate in [
        "/usr/bin/python3",
        "/opt/homebrew/bin/python3",
        "/usr/local/bin/python3",
    ] {
        let path = PathBuf::from(candidate);
        if path.is_file() {
            return Ok(path);
        }
    }
    let output = Command::new("which").arg("python3").output().ok();
    if let Some(output) = output.filter(|out| out.status.success()) {
        let path = PathBuf::from(String::from_utf8_lossy(&output.stdout).trim());
        if path.is_file() {
            return Ok(path);
        }
    }
    Err(Error::Config(
        "未找到可用的 python3，请先安装 Xcode Command Line Tools 或 Python 3".into(),
    ))
}

#[cfg(target_os = "macos")]
fn has_macos_write_access(app_path: &Path) -> bool {
    let Some(parent) = app_path.parent() else {
        return false;
    };
    let probe_file = parent.join(format!(".crbyok-l10n-probe-{}", std::process::id()));
    let can_write_parent = fs::OpenOptions::new()
        .create_new(true)
        .write(true)
        .open(&probe_file)
        .and_then(|mut f| f.write_all(b""))
        .is_ok();
    let _ = fs::remove_file(&probe_file);
    if !can_write_parent {
        return false;
    }
    let plist = app_path.join("Contents/Info.plist");
    fs::OpenOptions::new().write(true).open(&plist).is_ok()
}

#[cfg(target_os = "macos")]
fn run_macos_elevated(args: &[String], on_line: &impl Fn(String)) -> Result<()> {
    on_line("检测到目标目录需要管理员权限，正在请求系统授权…".into());
    let shell_cmd = args
        .iter()
        .map(|arg| format!("'{}'", arg.replace('\'', "'\\''")))
        .collect::<Vec<_>>()
        .join(" ");
    const SCRIPT: &str = concat!(
        "on run argv\n",
        "set cmd to item 1 of argv\n",
        "do shell script cmd with administrator privileges\n",
        "end run"
    );
    let output = Command::new("osascript")
        .args(["-e", SCRIPT, "--", &shell_cmd])
        .output()
        .map_err(|error| Error::Config(format!("调用系统管理员授权失败: {error}")))?;
    for line in String::from_utf8_lossy(&output.stdout).lines() {
        on_line(line.to_owned());
    }
    if output.status.success() {
        Ok(())
    } else {
        let stderr = String::from_utf8_lossy(&output.stderr).trim().to_owned();
        Err(Error::Config(if stderr.is_empty() {
            "管理员授权已取消或执行失败".into()
        } else {
            stderr
        }))
    }
}

fn execute_install(
    pack_dir: &Path,
    app_path: Option<&Path>,
    language: ClaudeDesktopLocalizationLanguage,
    allow_take_ownership: bool,
    on_line: impl Fn(String),
) -> Result<()> {
    let _ = allow_take_ownership;
    #[cfg(target_os = "macos")]
    {
        let python = resolve_macos_python3()?;
        let script = pack_dir.join("scripts/patch_claude_zh_cn.py");
        let target_app = app_path
            .map(Path::to_path_buf)
            .unwrap_or_else(|| PathBuf::from("/Applications/Claude.app"));
        let home = dirs::home_dir()
            .ok_or_else(|| Error::Config("cannot resolve user home directory".into()))?;

        // Step 1: clear any previous patched bundle before applying fresh localization.
        let pre_args = [
            python.display().to_string(),
            script.display().to_string(),
            "--app".into(),
            target_app.display().to_string(),
            "--user-home".into(),
            home.display().to_string(),
            "--restore-if-backup-exists".into(),
        ];
        // Step 2: apply localization + ad-hoc resign + launch Claude Desktop.
        let install_args = [
            python.display().to_string(),
            script.display().to_string(),
            "--app".into(),
            target_app.display().to_string(),
            "--user-home".into(),
            home.display().to_string(),
            "--lang".into(),
            language.as_str().into(),
            "--launch".into(),
        ];

        if has_macos_write_access(&target_app) {
            let mut pre_cmd = Command::new(&pre_args[0]);
            pre_cmd.args(&pre_args[1..]).current_dir(pack_dir);
            run_streaming_command(pre_cmd, &on_line)?;

            let mut cmd = Command::new(&install_args[0]);
            cmd.args(&install_args[1..]).current_dir(pack_dir);
            run_streaming_command(cmd, &on_line)?;
        } else {
            let combined = format!(
                "{} && {}",
                pre_args
                    .iter()
                    .map(|a| format!("'{}'", a.replace('\'', "'\\''")))
                    .collect::<Vec<_>>()
                    .join(" "),
                install_args
                    .iter()
                    .map(|a| format!("'{}'", a.replace('\'', "'\\''")))
                    .collect::<Vec<_>>()
                    .join(" "),
            );
            run_macos_elevated(&["/bin/sh".into(), "-c".into(), combined], &on_line)?;
        }
        return Ok(());
    }

    #[cfg(target_os = "windows")]
    {
        let script = pack_dir.join("scripts/install_windows.ps1");
        let mut cmd = Command::new("powershell.exe");
        cmd.args([
            "-NoProfile",
            "-ExecutionPolicy",
            "Bypass",
            "-File",
            &script.display().to_string(),
            "install",
            language.as_str(),
        ])
        .current_dir(pack_dir);
        if allow_take_ownership {
            cmd.arg("-AllowTakeOwnership");
        }
        if let Some(app_path) = app_path {
            cmd.args(["-ClaudePath", &app_path.display().to_string()]);
        }
        run_streaming_command(cmd, &on_line)?;
        return Ok(());
    }

    #[cfg(target_os = "linux")]
    {
        let script = pack_dir.join("scripts/install_linux.sh");
        let mut cmd = Command::new("bash");
        cmd.arg(&script)
            .arg("install")
            .arg(language.as_str())
            .current_dir(pack_dir);
        run_streaming_command(cmd, &on_line)?;
        return Ok(());
    }

    #[allow(unreachable_code)]
    Err(Error::Config("当前平台暂不支持 Claude Desktop 汉化".into()))
}

fn execute_restore(
    pack_dir: &Path,
    app_path: Option<&Path>,
    on_line: impl Fn(String),
) -> Result<()> {
    #[cfg(target_os = "macos")]
    {
        let python = resolve_macos_python3()?;
        let script = pack_dir.join("scripts/patch_claude_zh_cn.py");
        let target_app = app_path
            .map(Path::to_path_buf)
            .unwrap_or_else(|| PathBuf::from("/Applications/Claude.app"));
        let home = dirs::home_dir()
            .ok_or_else(|| Error::Config("cannot resolve user home directory".into()))?;
        let args = [
            python.display().to_string(),
            script.display().to_string(),
            "--app".into(),
            target_app.display().to_string(),
            "--user-home".into(),
            home.display().to_string(),
            "--restore".into(),
            "--launch".into(),
        ];
        if has_macos_write_access(&target_app) {
            let mut cmd = Command::new(&args[0]);
            cmd.args(&args[1..]).current_dir(pack_dir);
            run_streaming_command(cmd, &on_line)?;
        } else {
            run_macos_elevated(&args, &on_line)?;
        }
        return Ok(());
    }

    #[cfg(target_os = "windows")]
    {
        let script = pack_dir.join("scripts/install_windows.ps1");
        let mut cmd = Command::new("powershell.exe");
        cmd.args([
            "-NoProfile",
            "-ExecutionPolicy",
            "Bypass",
            "-File",
            &script.display().to_string(),
            "uninstall",
        ])
        .current_dir(pack_dir);
        if let Some(app_path) = app_path {
            cmd.args(["-ClaudePath", &app_path.display().to_string()]);
        }
        run_streaming_command(cmd, &on_line)?;
        return Ok(());
    }

    #[cfg(target_os = "linux")]
    {
        let script = pack_dir.join("scripts/install_linux.sh");
        let mut cmd = Command::new("bash");
        cmd.arg(&script).arg("uninstall").current_dir(pack_dir);
        run_streaming_command(cmd, &on_line)?;
        return Ok(());
    }

    #[allow(unreachable_code)]
    Err(Error::Config(
        "当前平台暂不支持 Claude Desktop 汉化还原".into(),
    ))
}

#[cfg(test)]
mod tests {
    use super::*;
    use zip::write::SimpleFileOptions;

    #[test]
    fn stripped_safe_relative_strips_root_and_rejects_traversal() {
        assert_eq!(
            stripped_safe_relative(Path::new("repo-abc/resources/manifest.json")).unwrap(),
            Some(PathBuf::from("resources/manifest.json"))
        );
        assert_eq!(
            stripped_safe_relative(Path::new("repo-abc/")).unwrap(),
            None
        );
        assert!(stripped_safe_relative(Path::new("repo-abc/../evil.txt")).is_err());
        assert!(stripped_safe_relative(Path::new("/etc/passwd")).is_err());
    }

    #[test]
    fn extract_zip_safe_extracts_valid_pack_and_rejects_traversal() {
        let mut buf = Cursor::new(Vec::new());
        {
            let mut writer = zip::ZipWriter::new(&mut buf);
            let opts = SimpleFileOptions::default();
            writer
                .start_file("javaht-1.4.36/resources/manifest.json", opts)
                .unwrap();
            writer.write_all(br#"{"language":"zh-CN"}"#).unwrap();
            writer
                .start_file("javaht-1.4.36/resources/frontend-zh-CN.json", opts)
                .unwrap();
            writer.write_all(b"{}").unwrap();
            writer
                .start_file("javaht-1.4.36/scripts/patch_claude_zh_cn.py", opts)
                .unwrap();
            writer.write_all(b"print('ok')").unwrap();
            writer
                .start_file("javaht-1.4.36/scripts/install_windows.ps1", opts)
                .unwrap();
            writer.write_all(b"# ps1").unwrap();
            writer
                .start_file("javaht-1.4.36/scripts/install_linux.sh", opts)
                .unwrap();
            writer.write_all(b"#!/bin/sh").unwrap();
            writer.finish().unwrap();
        }
        let dir = tempfile::tempdir().unwrap();
        let target = dir.path().join("1.4.36");
        extract_pack_archive(buf.get_ref(), true, &target).unwrap();
        assert!(is_valid_pack_dir(&target));

        let mut bad_buf = Cursor::new(Vec::new());
        {
            let mut writer = zip::ZipWriter::new(&mut bad_buf);
            writer
                .start_file("repo/../../escape.txt", SimpleFileOptions::default())
                .unwrap();
            writer.write_all(b"nope").unwrap();
            writer.finish().unwrap();
        }
        let bad_target = dir.path().join("bad");
        assert!(extract_pack_archive(bad_buf.get_ref(), true, &bad_target).is_err());
    }

    #[test]
    fn build_status_transitions_across_not_applied_applied_outdated_and_running() {
        let base_probe = ProbeInfo {
            supported: true,
            installed: true,
            app_path: Some(PathBuf::from("/Applications/Claude.app")),
            app_version: Some("19.56994.1".into()),
            patched_on_disk: false,
            has_backup: false,
            disk_language: None,
            cached_patch_version: Some("1.4.36".into()),
        };

        let fresh = build_status(
            base_probe.clone(),
            ClaudeDesktopLocalizationSettings::default(),
            None,
        );
        assert_eq!(fresh.state, ClaudeDesktopLocalizationState::NotApplied);

        let applied_settings = ClaudeDesktopLocalizationSettings {
            applied_language: Some(ClaudeDesktopLocalizationLanguage::ZhCn),
            applied_patch_version: Some("1.4.36".into()),
            applied_app_version: Some("19.56994.1".into()),
            cached_patch_version: Some("1.4.36".into()),
        };

        let applied = build_status(
            ProbeInfo {
                patched_on_disk: true,
                has_backup: true,
                ..base_probe.clone()
            },
            applied_settings.clone(),
            None,
        );
        assert_eq!(applied.state, ClaudeDesktopLocalizationState::Applied);
        assert_eq!(
            applied.applied_language,
            Some(ClaudeDesktopLocalizationLanguage::ZhCn)
        );

        let outdated = build_status(
            ProbeInfo {
                app_version: Some("19.57000.0".into()),
                patched_on_disk: false,
                has_backup: true,
                ..base_probe.clone()
            },
            applied_settings.clone(),
            None,
        );
        assert_eq!(outdated.state, ClaudeDesktopLocalizationState::Outdated);

        let running = build_status(
            base_probe,
            applied_settings,
            Some(ClaudeDesktopLocalizationJob {
                action: ClaudeDesktopLocalizationAction::Install,
                phase: ClaudeDesktopLocalizationPhase::Patching,
                running: true,
                language: Some(ClaudeDesktopLocalizationLanguage::ZhCn),
                error: None,
                logs: vec![],
                started_at_ms: 1,
                finished_at_ms: None,
            }),
        );
        assert_eq!(running.state, ClaudeDesktopLocalizationState::Running);
    }

    #[test]
    fn parse_locale_language_recognizes_zh_variants() {
        assert_eq!(
            parse_locale_language("zh-CN"),
            Some(ClaudeDesktopLocalizationLanguage::ZhCn)
        );
        assert_eq!(
            parse_locale_language("zh-Hans"),
            Some(ClaudeDesktopLocalizationLanguage::ZhCn)
        );
        assert_eq!(
            parse_locale_language("zh-TW"),
            Some(ClaudeDesktopLocalizationLanguage::ZhTw)
        );
        assert_eq!(
            parse_locale_language("zh-Hant"),
            Some(ClaudeDesktopLocalizationLanguage::ZhTw)
        );
        assert_eq!(
            parse_locale_language("zh-HK"),
            Some(ClaudeDesktopLocalizationLanguage::ZhHk)
        );
        assert_eq!(parse_locale_language("en-US"), None);
    }
}
