//! Loads and validates process-level server configuration.
use std::{
    env, fs,
    io::Write,
    net::SocketAddr,
    path::{Path, PathBuf},
    sync::{Arc, Mutex},
    time::Duration,
};

#[cfg(unix)]
use std::os::unix::fs::{DirBuilderExt, PermissionsExt};

use crate::{Error, Result};

/// Platform application-data directory owned by the desktop product. This is
/// the value Tauri reports as `app_data_dir()`: the platform data directory
/// plus the bundle identifier from `tauri.conf.json`. A test keeps the two in
/// sync; the server crate cannot read the Tauri config at runtime.
const APP_DIRECTORY_NAME: &str = "dev.crbyok.desktop";
/// Storage layout written under the application-data directory. Bump when the
/// on-disk layout moves; it is independent of the product version.
pub const STORAGE_LAYOUT_VERSION: u32 = 1;
/// Origins the desktop WebView itself runs on. The window loads the packaged
/// assets instead of a loopback URL, so its control API requests arrive
/// cross-origin. They are matched as exact header strings: `tauri://localhost`
/// is not a special URL scheme, so `url` treats it as an opaque origin whose
/// serialisation is `null`, and accepting `null` would also admit `file://`
/// documents and sandboxed frames.
pub const DESKTOP_WEBVIEW_ORIGINS: [&str; 2] = ["tauri://localhost", "http://tauri.localhost"];
/// Directories the 1.x releases owned. 2.0 never reads, writes or deletes them.
const LEGACY_DATA_DIR_NAMES: [&str; 1] = [".cursor-byok-v3"];
pub const STORAGE_DIRECTORY_NAME: &str = "storage-v1";
pub const CONFIG_DIR_NAME: &str = "config";
pub const RUNTIME_DIR_NAME: &str = "runtime";
pub const CONFIG_DATABASE_FILE_NAME: &str = "config.sqlite3";
pub const RUNTIME_DATABASE_FILE_NAME: &str = "runtime.sqlite3";
pub const VAULT_FILE_NAME: &str = "vault.enc";
const CONTROL_TOKEN_FILE_NAME: &str = "control.token";
const DEFAULT_PROVIDER_REQUEST_TIMEOUT: Duration = Duration::from_secs(60 * 60);
const DEFAULT_PROVIDER_STREAM_IDLE_TIMEOUT: Duration = Duration::from_secs(30 * 60);

/// Returns whether `path` is one of the directories owned by 1.x, or lies
/// inside one.
pub fn is_legacy_data_dir(path: &Path) -> bool {
    path.components().any(|component| {
        component
            .as_os_str()
            .to_str()
            .is_some_and(|name| LEGACY_DATA_DIR_NAMES.contains(&name))
    })
}

fn data_dir_path() -> Result<PathBuf> {
    if let Some(value) = env::var_os("CRBYOK_DATA_DIR") {
        let path = PathBuf::from(value);
        if !path.is_absolute() {
            return Err(Error::Config(
                "CRBYOK_DATA_DIR must be an absolute path".into(),
            ));
        }
        return Ok(path);
    }
    let data_dir = dirs::data_dir()
        .ok_or_else(|| Error::Config("cannot resolve the platform data directory".into()))?
        .join(APP_DIRECTORY_NAME);
    if is_legacy_data_dir(&data_dir) {
        return Err(Error::Config(
            "the platform data directory resolved to a 1.x location; refusing to reuse it".into(),
        ));
    }
    Ok(data_dir)
}

#[cfg(test)]
fn default_data_dir() -> Result<PathBuf> {
    data_dir_path()
}

pub fn managed_data_dir() -> Result<PathBuf> {
    let data_dir = data_dir_path()?;
    fs::create_dir_all(&data_dir)?;
    let metadata = fs::symlink_metadata(&data_dir)?;
    if !metadata.is_dir() || metadata.file_type().is_symlink() {
        return Err(Error::Config(
            "data directory must be a real directory, not a symlink".into(),
        ));
    }
    #[cfg(unix)]
    fs::set_permissions(&data_dir, fs::Permissions::from_mode(0o700))?;
    Ok(data_dir)
}

pub fn storage_dir() -> Result<PathBuf> {
    let data_dir = managed_data_dir()?;
    let dir = data_dir.join(STORAGE_DIRECTORY_NAME);
    fs::create_dir_all(&dir)?;
    Ok(dir)
}

/// Rebuildable caches: Semble indexes and model assets, fetched web content,
/// and anything else derived from a source that can be produced again.
///
/// They live inside the storage root so the quota accounts for them and a
/// runtime reset removes them together with the runtime database.
pub fn cache_dir() -> Result<PathBuf> {
    let dir = storage_dir()?.join("cache");
    fs::create_dir_all(&dir)?;
    Ok(dir)
}

pub fn config_db_path() -> Result<PathBuf> {
    let dir = storage_dir()?.join(CONFIG_DIR_NAME);
    fs::create_dir_all(&dir)?;
    Ok(dir.join(CONFIG_DATABASE_FILE_NAME))
}

pub fn runtime_db_path() -> Result<PathBuf> {
    let dir = storage_dir()?.join(RUNTIME_DIR_NAME);
    fs::create_dir_all(&dir)?;
    Ok(dir.join(RUNTIME_DATABASE_FILE_NAME))
}

pub fn default_config_database_url() -> Result<String> {
    let path = config_db_path()?;
    let path_str = path
        .to_str()
        .ok_or_else(|| Error::Config("config database path is not valid UTF-8".into()))?;
    Ok(format!("sqlite://{path_str}"))
}

pub fn default_runtime_database_url() -> Result<String> {
    let path = runtime_db_path()?;
    let path_str = path
        .to_str()
        .ok_or_else(|| Error::Config("runtime database path is not valid UTF-8".into()))?;
    Ok(format!("sqlite://{path_str}"))
}

/// Owner-readable token for the most recently started server process.
pub fn control_token_path() -> Result<PathBuf> {
    Ok(data_dir_path()?.join(CONTROL_TOKEN_FILE_NAME))
}

/// All configurations in this process share one launch token. Existing token
/// files are never an authentication source. File permissions protect other OS
/// accounts; a process running as the same user can read the token too.
fn control_token_from_env() -> Result<Arc<str>> {
    static TOKEN: Mutex<Option<Arc<str>>> = Mutex::new(None);
    let mut cached = TOKEN
        .lock()
        .map_err(|_| Error::Config("control token initialization lock poisoned".into()))?;
    if let Some(token) = cached.as_ref() {
        return Ok(token.clone());
    }
    let configured = match env::var("CRBYOK_CONTROL_TOKEN") {
        Ok(value) => Some(value),
        Err(env::VarError::NotPresent) => None,
        Err(env::VarError::NotUnicode(_)) => {
            return Err(Error::Config(
                "CRBYOK_CONTROL_TOKEN must contain only visible ASCII characters".into(),
            ));
        }
    };
    let token = generate_control_token(configured.as_deref())?;
    *cached = Some(token.clone());
    Ok(token)
}

pub(crate) fn publish_launch_control_token(token: &str) -> Result<()> {
    let path = control_token_path()?;
    publish_control_token(&path, token)?;
    tracing::info!(path = %path.display(), "control API token written to owner-only file");
    Ok(())
}

pub(crate) fn validate_control_token(token: &str) -> Result<()> {
    if token.is_empty() || token.len() > 4096 || !token.bytes().all(|byte| byte.is_ascii_graphic())
    {
        return Err(Error::Config(
            "CRBYOK_CONTROL_TOKEN must contain 1 to 4096 visible ASCII characters without spaces"
                .into(),
        ));
    }
    Ok(())
}

fn generate_control_token(configured: Option<&str>) -> Result<Arc<str>> {
    let token = match configured {
        Some(value) => value.to_owned(),
        None => format!(
            "{}{}",
            uuid::Uuid::new_v4().simple(),
            uuid::Uuid::new_v4().simple()
        ),
    };
    validate_control_token(&token)?;
    Ok(Arc::from(token))
}

#[cfg(test)]
fn create_control_token(configured: Option<&str>, path: &Path) -> Result<Arc<str>> {
    let token = generate_control_token(configured)?;
    publish_control_token(path, &token)?;
    Ok(token)
}

fn publish_control_token(path: &Path, token: &str) -> Result<()> {
    let directory = path
        .parent()
        .ok_or_else(|| Error::Config("control token path has no parent directory".into()))?;
    #[cfg_attr(not(unix), allow(unused_mut))]
    let mut builder = fs::DirBuilder::new();
    #[cfg(unix)]
    builder.mode(0o700);
    match builder.create(directory) {
        Ok(()) => {}
        Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => {}
        Err(error) => return Err(error.into()),
    }
    let metadata = fs::symlink_metadata(directory)?;
    if !metadata.is_dir() || metadata.file_type().is_symlink() {
        return Err(Error::Config(
            "control token directory must be a real directory, not a symlink".into(),
        ));
    }
    #[cfg(unix)]
    fs::set_permissions(directory, fs::Permissions::from_mode(0o700))?;
    // tempfile creates the new inode with mode 0600. Publish only after writing:
    // rename replaces an old file or symlink without following its target.
    let mut file = tempfile::Builder::new()
        .prefix(".control-token-")
        .tempfile_in(directory)?;
    #[cfg(unix)]
    file.as_file()
        .set_permissions(fs::Permissions::from_mode(0o600))?;
    file.write_all(token.as_bytes())?;
    file.as_file().sync_all()?;
    file.persist(path).map_err(|error| error.error)?;
    Ok(())
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ProviderKind {
    OpenAiChat,
    OpenAiResponses,
    Anthropic,
    Gemini,
}

#[derive(Clone)]
pub struct ProviderConfig {
    pub kind: ProviderKind,
    pub request_url: String,
    pub api_key: String,
    pub custom_headers: reqwest::header::HeaderMap,
    pub max_output_tokens: Option<u64>,
    pub request_timeout: Duration,
    pub allowed_body_fields: Option<std::collections::HashSet<String>>,
}

#[derive(Clone, Copy, Debug, Default, serde::Deserialize, serde::Serialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum RunMode {
    #[default]
    Standard,
    Lite,
}

impl std::str::FromStr for RunMode {
    type Err = Error;

    fn from_str(value: &str) -> Result<Self> {
        match value {
            "standard" => Ok(Self::Standard),
            "lite" => Ok(Self::Lite),
            _ => Err(Error::Config(format!(
                "invalid CRBYOK_RUN_MODE: expected standard or lite, got {value}"
            ))),
        }
    }
}

#[derive(Clone)]
pub struct Config {
    pub listen_addr: SocketAddr,
    pub database_url: String,
    pub config_database_url: String,
    pub runtime_database_url: String,
    /// Overrides the saved storage mode for this launch when set.
    pub run_mode: Option<RunMode>,
    pub provider_request_timeout: Duration,
    pub provider_stream_idle_timeout: Duration,
    pub console: Option<ConsoleSource>,
    pub use_persisted_ports: bool,
    /// Mandatory token for the control API in desktop and development server modes.
    pub control_token: Arc<str>,
    /// Whether the control API must accept the desktop WebView origins. Only the
    /// desktop shell sets this: the development server is loaded from its own
    /// loopback origin and has no WebView to serve.
    pub accept_desktop_webview_origins: bool,
    /// 面向用户的应用版本;桌面壳会覆盖为自身版本,用于插件 minAppVersion 门控。
    pub app_version: String,
}

#[derive(Clone)]
pub enum ConsoleSource {
    Directory(PathBuf),
    Proxy(url::Url),
}

impl Config {
    pub fn from_env() -> Result<Self> {
        let control_token = control_token_from_env()?;
        let listen_addr = env::var("CRBYOK_LISTEN_ADDR")
            .unwrap_or_else(|_| "127.0.0.1:3000".into())
            .parse()
            .map_err(|error| Error::Config(format!("invalid CRBYOK_LISTEN_ADDR: {error}")))?;
        let request_timeout = match env::var("CRBYOK_PROVIDER_TIMEOUT_SECONDS") {
            Ok(value) => Duration::from_secs(value.parse().map_err(|error| {
                Error::Config(format!("invalid CRBYOK_PROVIDER_TIMEOUT_SECONDS: {error}"))
            })?),
            Err(env::VarError::NotPresent) => DEFAULT_PROVIDER_REQUEST_TIMEOUT,
            Err(error) => {
                return Err(Error::Config(format!(
                    "invalid CRBYOK_PROVIDER_TIMEOUT_SECONDS: {error}"
                )))
            }
        };
        let console_dir = env::var_os("CRBYOK_CONSOLE_DIR").map(PathBuf::from);
        let console_proxy = env::var("CRBYOK_CONSOLE_PROXY")
            .ok()
            .map(|value| {
                value.parse().map_err(|error| {
                    Error::Config(format!("invalid CRBYOK_CONSOLE_PROXY: {error}"))
                })
            })
            .transpose()?;
        let console = match (console_dir, console_proxy) {
            (Some(_), Some(_)) => {
                return Err(Error::Config(
                    "CRBYOK_CONSOLE_DIR and CRBYOK_CONSOLE_PROXY cannot both be set".into(),
                ))
            }
            (Some(directory), None) => Some(ConsoleSource::Directory(directory)),
            (None, Some(proxy)) => Some(ConsoleSource::Proxy(proxy)),
            (None, None) => None,
        };
        let (config_database_url, runtime_database_url) = database_urls_from_env()?;
        Ok(Self {
            listen_addr,
            database_url: config_database_url.clone(),
            config_database_url,
            runtime_database_url,
            run_mode: run_mode_from_env()?,
            provider_request_timeout: request_timeout,
            provider_stream_idle_timeout: DEFAULT_PROVIDER_STREAM_IDLE_TIMEOUT,
            console,
            use_persisted_ports: false,
            control_token,
            accept_desktop_webview_origins: false,
            app_version: env!("CARGO_PKG_VERSION").into(),
        })
    }

    pub fn desktop() -> Result<Self> {
        let control_token = control_token_from_env()?;
        let config_database_url = default_config_database_url()?;
        let runtime_database_url = default_runtime_database_url()?;
        Ok(Self {
            listen_addr: "127.0.0.1:0"
                .parse()
                .expect("desktop listen address is static"),
            database_url: config_database_url.clone(),
            config_database_url,
            runtime_database_url,
            run_mode: run_mode_from_env()?,
            provider_request_timeout: DEFAULT_PROVIDER_REQUEST_TIMEOUT,
            provider_stream_idle_timeout: DEFAULT_PROVIDER_STREAM_IDLE_TIMEOUT,
            console: None,
            use_persisted_ports: true,
            control_token,
            accept_desktop_webview_origins: true,
            app_version: env!("CARGO_PKG_VERSION").into(),
        })
    }
}

fn run_mode_from_env() -> Result<Option<RunMode>> {
    match env::var("CRBYOK_RUN_MODE") {
        Ok(value) => value.parse().map(Some),
        Err(env::VarError::NotPresent) => Ok(None),
        Err(error) => Err(Error::Config(format!("invalid CRBYOK_RUN_MODE: {error}"))),
    }
}

fn database_urls_from_env() -> Result<(String, String)> {
    let config_url = match env::var("CRBYOK_CONFIG_DATABASE_URL") {
        Ok(url) => Some(url),
        Err(env::VarError::NotPresent) => None,
        Err(error) => {
            return Err(Error::Config(format!(
                "invalid CRBYOK_CONFIG_DATABASE_URL: {error}"
            )))
        }
    };
    let runtime_url = match env::var("CRBYOK_RUNTIME_DATABASE_URL") {
        Ok(url) => Some(url),
        Err(env::VarError::NotPresent) => None,
        Err(error) => {
            return Err(Error::Config(format!(
                "invalid CRBYOK_RUNTIME_DATABASE_URL: {error}"
            )))
        }
    };

    match (config_url, runtime_url) {
        (Some(c), Some(r)) => Ok((c, r)),
        (Some(c), None) => {
            let r = default_runtime_database_url()?;
            Ok((c, r))
        }
        (None, Some(r)) => {
            let c = default_config_database_url()?;
            Ok((c, r))
        }
        (None, None) => match env::var("CRBYOK_DATABASE_URL") {
            Ok(url) => Ok(split_database_url(&url)),
            Err(env::VarError::NotPresent) => Ok((
                default_config_database_url()?,
                default_runtime_database_url()?,
            )),
            Err(error) => Err(Error::Config(format!(
                "invalid CRBYOK_DATABASE_URL: {error}"
            ))),
        },
    }
}

pub fn split_database_url(database_url: &str) -> (String, String) {
    let trimmed = database_url.trim();
    if trimmed == ":memory:"
        || trimmed == "sqlite::memory:"
        || trimmed.starts_with("sqlite::memory:")
        || trimmed.contains("mode=memory")
    {
        return ("sqlite::memory:".to_string(), "sqlite::memory:".to_string());
    }

    let database = database_url
        .trim_start_matches("sqlite://")
        .trim_start_matches("sqlite:");
    let (filename, query) = database.split_once('?').unwrap_or((database, ""));
    let path = Path::new(filename);

    let query_suffix = if query.is_empty() {
        String::new()
    } else {
        format!("?{query}")
    };

    let file_name = path
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("database.sqlite3");
    let parent = path.parent().unwrap_or_else(|| Path::new(""));

    if file_name == CONFIG_DATABASE_FILE_NAME {
        let runtime_path = if parent.ends_with(CONFIG_DIR_NAME) {
            parent
                .parent()
                .unwrap_or_else(|| Path::new(""))
                .join(RUNTIME_DIR_NAME)
                .join(RUNTIME_DATABASE_FILE_NAME)
        } else {
            parent.join(RUNTIME_DATABASE_FILE_NAME)
        };
        return (
            format!("sqlite://{}{query_suffix}", path.display()),
            format!("sqlite://{}{query_suffix}", runtime_path.display()),
        );
    }

    if file_name == RUNTIME_DATABASE_FILE_NAME {
        let config_path = if parent.ends_with(RUNTIME_DIR_NAME) {
            parent
                .parent()
                .unwrap_or_else(|| Path::new(""))
                .join(CONFIG_DIR_NAME)
                .join(CONFIG_DATABASE_FILE_NAME)
        } else {
            parent.join(CONFIG_DATABASE_FILE_NAME)
        };
        return (
            format!("sqlite://{}{query_suffix}", config_path.display()),
            format!("sqlite://{}{query_suffix}", path.display()),
        );
    }

    let stem = path
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or("database");

    if let Some(base_stem) = stem.strip_suffix(".config") {
        let runtime_path = parent.join(format!("{base_stem}.runtime.sqlite3"));
        return (
            format!("sqlite://{}{query_suffix}", path.display()),
            format!("sqlite://{}{query_suffix}", runtime_path.display()),
        );
    }

    if let Some(base_stem) = stem.strip_suffix(".runtime") {
        let config_path = parent.join(format!("{base_stem}.config.sqlite3"));
        return (
            format!("sqlite://{}{query_suffix}", config_path.display()),
            format!("sqlite://{}{query_suffix}", path.display()),
        );
    }

    if path.exists() {
        return (database_url.to_string(), database_url.to_string());
    }

    let config_path = parent.join(format!("{stem}.config.sqlite3"));
    let runtime_path = parent.join(format!("{stem}.runtime.sqlite3"));
    (
        format!("sqlite://{}{query_suffix}", config_path.display()),
        format!("sqlite://{}{query_suffix}", runtime_path.display()),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn run_mode_accepts_only_standard_and_lite() {
        for (value, expected) in [("standard", RunMode::Standard), ("lite", RunMode::Lite)] {
            assert_eq!(value.parse::<RunMode>().unwrap(), expected);
            assert_eq!(
                serde_json::to_string(&expected).unwrap(),
                format!("\"{value}\"")
            );
            assert_eq!(
                serde_json::from_str::<RunMode>(&format!("\"{value}\"")).unwrap(),
                expected
            );
        }
        assert_eq!(RunMode::default(), RunMode::Standard);
        assert!("memory".parse::<RunMode>().is_err());
        assert!(serde_json::from_str::<RunMode>("\"memory\"").is_err());
    }

    #[test]
    fn generated_control_tokens_rotate_and_ignore_existing_file_contents() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("control.token");
        fs::write(&path, "an-old-persisted-token").unwrap();
        let first = create_control_token(None, &path).unwrap();
        assert_eq!(first.len(), 64);
        assert!(first.bytes().all(|byte| byte.is_ascii_hexdigit()));
        assert_eq!(fs::read_to_string(&path).unwrap(), first.as_ref());
        let second = create_control_token(None, &path).unwrap();
        assert_ne!(first, second);
        assert_eq!(fs::read_to_string(&path).unwrap(), second.as_ref());
    }

    #[test]
    fn configured_control_tokens_are_preserved_and_invalid_values_fail_closed() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("control.token");
        let token = "operator-token/with+header=safe\"characters";
        assert_eq!(
            create_control_token(Some(token), &path).unwrap().as_ref(),
            token
        );
        for invalid in ["", " ", " token", "token ", "a\tb", "a\r\nb", "a\0b", "é"] {
            assert!(create_control_token(Some(invalid), &path).is_err());
            assert_eq!(fs::read_to_string(&path).unwrap(), token);
        }
        assert!(validate_control_token(&"x".repeat(4097)).is_err());
    }

    #[cfg(unix)]
    #[test]
    fn token_publication_replaces_insecure_files_and_symlinks_without_touching_targets() {
        use std::os::unix::fs::symlink;
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("control.token");
        fs::write(&path, "old").unwrap();
        fs::set_permissions(&path, fs::Permissions::from_mode(0o666)).unwrap();
        create_control_token(Some("new-token"), &path).unwrap();
        assert_eq!(
            fs::metadata(&path).unwrap().permissions().mode() & 0o777,
            0o600
        );
        let target = directory.path().join("unrelated-file");
        fs::write(&target, "keep-me").unwrap();
        fs::remove_file(&path).unwrap();
        symlink(&target, &path).unwrap();
        create_control_token(Some("next-token"), &path).unwrap();
        assert_eq!(fs::read_to_string(&target).unwrap(), "keep-me");
        assert!(!fs::symlink_metadata(&path)
            .unwrap()
            .file_type()
            .is_symlink());
        assert_eq!(fs::read_to_string(&path).unwrap(), "next-token");
        assert_eq!(
            fs::metadata(&path).unwrap().permissions().mode() & 0o777,
            0o600
        );
        fs::remove_file(&path).unwrap();
        fs::hard_link(&target, &path).unwrap();
        create_control_token(Some("another-token"), &path).unwrap();
        assert_eq!(fs::read_to_string(&target).unwrap(), "keep-me");
    }

    #[cfg(unix)]
    #[test]
    fn token_publication_refuses_a_symlinked_directory() {
        use std::os::unix::fs::symlink;
        let directory = tempfile::tempdir().unwrap();
        let target = directory.path().join("target");
        fs::create_dir(&target).unwrap();
        let link = directory.path().join("link");
        symlink(&target, &link).unwrap();
        assert!(create_control_token(None, &link.join("control.token")).is_err());
        assert!(!target.join("control.token").exists());
    }

    #[cfg(unix)]
    #[test]
    fn desktop_and_development_servers_require_a_fresh_launch_token() {
        let directory = tempfile::tempdir().unwrap();
        let run = || {
            let output = std::process::Command::new(env::current_exe().unwrap())
                .args([
                    "--exact",
                    "config::tests::control_auth_default_constructor_child",
                    "--nocapture",
                    "--test-threads=1",
                ])
                .env("HOME", directory.path())
                .env("CRBYOK_AUTH_TEST_HOME", directory.path())
                .env("XDG_DATA_HOME", directory.path())
                .env("CRBYOK_DATABASE_URL", "sqlite::memory:")
                .env_remove("CRBYOK_CONTROL_TOKEN")
                .env_remove("CRBYOK_CONSOLE_DIR")
                .env_remove("CRBYOK_CONSOLE_PROXY")
                .env_remove("CRBYOK_LISTEN_ADDR")
                .env_remove("CRBYOK_PROVIDER_TIMEOUT_SECONDS")
                .env_remove("CRBYOK_RUN_MODE")
                .env_remove("CRBYOK_DATA_DIR")
                .output()
                .unwrap();
            assert!(
                output.status.success(),
                "{}\n{}",
                String::from_utf8_lossy(&output.stdout),
                String::from_utf8_lossy(&output.stderr)
            );
            fs::read_to_string(find_control_token(directory.path())).unwrap()
        };
        let first = run();
        let second = run();
        assert_ne!(first, second);
    }

    /// Locates the token file below `root` without depending on how the
    /// platform maps `HOME` and `XDG_DATA_HOME` onto `dirs::data_dir()`.
    #[cfg(unix)]
    fn find_control_token(root: &Path) -> PathBuf {
        let mut pending = vec![root.to_path_buf()];
        while let Some(directory) = pending.pop() {
            for entry in fs::read_dir(&directory).unwrap() {
                let path = entry.unwrap().path();
                if path.is_dir() {
                    pending.push(path);
                } else if path
                    .file_name()
                    .is_some_and(|name| name == CONTROL_TOKEN_FILE_NAME)
                {
                    return path;
                }
            }
        }
        panic!("no control token under {}", root.display());
    }

    #[cfg(unix)]
    #[test]
    fn control_auth_default_constructor_child() {
        let Some(home) = env::var_os("CRBYOK_AUTH_TEST_HOME") else {
            return;
        };
        let expected_path = default_data_dir().unwrap().join(CONTROL_TOKEN_FILE_NAME);
        assert_eq!(control_token_path().unwrap(), expected_path);
        assert!(
            expected_path.starts_with(&home),
            "{} must stay inside {}",
            expected_path.display(),
            Path::new(&home).display()
        );
        assert!(!is_legacy_data_dir(&expected_path));
        let server = Config::from_env().unwrap();
        assert!(server.console.is_none());
        assert_eq!(server.control_token.len(), 64);
        let desktop = Config::desktop().unwrap();
        assert_eq!(server.control_token, desktop.control_token);
        env::set_var("CRBYOK_CONSOLE_PROXY", "http://127.0.0.1:1420");
        let development = Config::from_env().unwrap();
        assert!(matches!(development.console, Some(ConsoleSource::Proxy(_))));
        assert_eq!(server.control_token, development.control_token);
        let previous = fs::read_to_string(&expected_path).ok();
        // Constructing another configuration must not replace a running server's
        // token. Only the App holding the process lock publishes its credential.
        let invalid = Config::from_env().unwrap();
        assert_eq!(invalid.control_token, server.control_token);
        assert_eq!(fs::read_to_string(&expected_path).ok(), previous);
        publish_launch_control_token(&server.control_token).unwrap();
        assert_eq!(
            fs::read_to_string(expected_path).unwrap(),
            server.control_token.as_ref()
        );
    }

    #[test]
    fn provider_timeout_defaults_match_runtime_boundaries() {
        assert_eq!(
            DEFAULT_PROVIDER_STREAM_IDLE_TIMEOUT,
            Duration::from_secs(30 * 60)
        );
        assert_eq!(
            DEFAULT_PROVIDER_REQUEST_TIMEOUT,
            Duration::from_secs(60 * 60)
        );
    }

    #[test]
    fn legacy_data_directories_are_recognised_wherever_they_appear() {
        for path in [
            PathBuf::from("/home/user/.cursor-byok-v3"),
            PathBuf::from("C:/Users/user/.cursor-byok-v3"),
            PathBuf::from("/home/user/.cursor-byok-v3/cache/semble"),
        ] {
            assert!(is_legacy_data_dir(&path), "{}", path.display());
        }
        assert!(!is_legacy_data_dir(Path::new(
            "/home/user/.local/share/dev.crbyok.desktop"
        )));
        assert!(!is_legacy_data_dir(Path::new(".cursor-byok-v3-copy")));
    }

    /// The server crate and the Tauri shell must resolve the same data root:
    /// Tauri reports `<platform data dir>/<bundle identifier>`.
    #[test]
    fn data_root_matches_the_tauri_bundle_identifier() {
        let config: serde_json::Value =
            serde_json::from_str(include_str!("../../apps/desktop/src-tauri/tauri.conf.json"))
                .unwrap();
        assert_eq!(config["identifier"], APP_DIRECTORY_NAME);
        assert_ne!(APP_DIRECTORY_NAME, LEGACY_DATA_DIR_NAMES[0]);
    }

    #[test]
    fn storage_layout_version_is_independent_of_the_product_version() {
        assert_eq!(STORAGE_LAYOUT_VERSION, 1);
        assert_ne!(
            STORAGE_LAYOUT_VERSION.to_string(),
            env!("CARGO_PKG_VERSION")
        );
    }

    /// Derived data (Semble indexes, web/ad content, model assets) must live
    /// under the storage root so the quota and the retention sweep see it.
    #[test]
    fn rebuildable_caches_live_inside_the_storage_root() {
        let expected = default_data_dir()
            .unwrap()
            .join(STORAGE_DIRECTORY_NAME)
            .join("cache");
        assert_eq!(cache_dir().unwrap(), expected);
    }

    #[test]
    fn split_database_url_splits_memory_and_derived_paths() {
        assert_eq!(
            split_database_url("sqlite::memory:"),
            ("sqlite::memory:".into(), "sqlite::memory:".into())
        );
        assert_eq!(
            split_database_url("sqlite://test?mode=memory&cache=shared"),
            ("sqlite::memory:".into(), "sqlite::memory:".into())
        );
        let directory = tempfile::tempdir().unwrap();
        let test_db = directory.path().join("fixture.db");
        let (config_url, runtime_url) =
            split_database_url(&format!("sqlite://{}", test_db.display()));
        assert!(config_url.ends_with("fixture.config.sqlite3"));
        assert!(runtime_url.ends_with("fixture.runtime.sqlite3"));

        let standard_config = directory
            .path()
            .join("storage-v1")
            .join("config")
            .join("config.sqlite3");
        let (c, r) = split_database_url(&format!("sqlite://{}", standard_config.display()));
        assert!(c.ends_with("config.sqlite3"));
        assert!(r.ends_with("runtime.sqlite3"));
    }
}
