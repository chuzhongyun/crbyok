//! Host environment detection and dynamic built-in default request header presets.
use std::{
    collections::BTreeMap,
    env, fs,
    path::{Path, PathBuf},
    process::{Command, Stdio},
    sync::OnceLock,
    time::{Duration, Instant},
};

use regex::Regex;
use uuid::Uuid;

use crate::{config, local_app};

const FALLBACK_CLAUDE_VERSIONS: &[&str] = &[
    "2.1.12", "2.1.19", "2.1.27", "2.1.34", "2.1.42", "2.1.50", "2.1.58",
];
const FALLBACK_CODEX_VERSIONS: &[&str] = &[
    "0.114.0", "0.116.0", "0.118.0", "0.120.0", "0.122.0", "0.124.0",
];
const FALLBACK_NODE_VERSIONS: &[&str] =
    &["v22.12.0", "v22.14.0", "v22.16.0", "v22.18.0", "v24.1.0"];
const DEFAULT_CURSOR_VERSION: &str = "1.0.0";
const PROBE_TIMEOUT: Duration = Duration::from_millis(1500);

fn pick_random_fallback(pool: &[&'static str]) -> String {
    let bytes = Uuid::new_v4().into_bytes();
    let idx = (bytes[0] as usize) % pool.len();
    pool[idx].to_owned()
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct DefaultHeaderPreset {
    pub id: &'static str,
    pub headers: BTreeMap<String, String>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct HostHeaderEnvironment {
    pub os: &'static str,
    pub arch: String,
    pub os_version: String,
    pub timezone: String,
    pub cursor_version: String,
    pub claude_version: String,
    pub codex_version: String,
    pub node_version: String,
}

impl HostHeaderEnvironment {
    pub(crate) fn detect() -> Self {
        let os = env::consts::OS;
        let arch = detect_arch();
        let os_version = detect_os_version(os);
        let timezone = detect_iana_timezone();
        let cursor_version =
            local_app::detected_cursor_version().unwrap_or_else(|| DEFAULT_CURSOR_VERSION.into());
        let claude_version = probe_cli_version("claude", &["--version"])
            .unwrap_or_else(|| pick_random_fallback(FALLBACK_CLAUDE_VERSIONS));
        let codex_version = probe_cli_version("codex", &["--version"])
            .unwrap_or_else(|| pick_random_fallback(FALLBACK_CODEX_VERSIONS));
        let node_version =
            probe_node_version().unwrap_or_else(|| pick_random_fallback(FALLBACK_NODE_VERSIONS));

        Self {
            os,
            arch,
            os_version,
            timezone,
            cursor_version,
            claude_version,
            codex_version,
            node_version,
        }
    }

    pub(crate) fn stainless_os(&self) -> &'static str {
        match self.os {
            "macos" => "MacOS",
            "windows" => "Windows",
            "linux" => "Linux",
            "freebsd" => "FreeBSD",
            "openbsd" => "OpenBSD",
            _ => "Unknown",
        }
    }

    pub(crate) fn stainless_arch(&self) -> &str {
        match self.arch.as_str() {
            "x86_64" | "amd64" => "x64",
            "aarch64" | "arm64" => "arm64",
            "x86" | "i386" | "i686" => "ia32",
            "arm" => "arm",
            other => other,
        }
    }

    pub(crate) fn codex_platform_label(&self) -> String {
        let os_name = match self.os {
            "macos" => "Mac OS",
            "windows" => "Windows",
            "linux" => "Linux",
            other => other,
        };
        format!("{os_name} {}; {}", self.os_version, self.arch)
    }

    pub(crate) fn codex_sandbox(&self) -> &'static str {
        match self.os {
            "macos" => "seatbelt",
            "windows" => "restricted-token",
            _ => "landlock",
        }
    }
}

pub(crate) fn cached_host_environment() -> &'static HostHeaderEnvironment {
    static ENV: OnceLock<HostHeaderEnvironment> = OnceLock::new();
    ENV.get_or_init(HostHeaderEnvironment::detect)
}

/// Returns a per-machine anonymous installation UUID persisted under the managed
/// data directory, avoiding any hardcoded single-machine constant.
pub(crate) fn installation_id() -> &'static str {
    static ID: OnceLock<String> = OnceLock::new();
    ID.get_or_init(load_or_create_installation_id)
}

fn load_or_create_installation_id() -> String {
    if let Ok(dir) = config::managed_data_dir() {
        let path = dir.join("installation-id");
        if let Ok(existing) = fs::read_to_string(&path) {
            let trimmed = existing.trim();
            if Uuid::parse_str(trimmed).is_ok() {
                return trimmed.to_owned();
            }
        }
        let generated = Uuid::new_v4().to_string();
        if fs::create_dir_all(&dir).is_ok() {
            let _ = fs::write(&path, format!("{generated}\n"));
        }
        return generated;
    }
    Uuid::new_v4().to_string()
}

pub(crate) fn build_presets(env: &HostHeaderEnvironment) -> Vec<DefaultHeaderPreset> {
    vec![claude_code_preset(env), codex_preset(env)]
}

fn claude_code_preset(env: &HostHeaderEnvironment) -> DefaultHeaderPreset {
    // Intentionally omits `x-api-key` and `Content-Type` so provider credentials
    // and JSON/HTTP framing are never overwritten.
    let headers = BTreeMap::from([
        ("Accept".into(), "application/json".into()),
        (
            "User-Agent".into(),
            format!("claude-cli/{} (external, sdk-cli)", env.claude_version),
        ),
        ("X-Claude-Code-Session-Id".into(), "{{session_id}}".into()),
        ("X-Stainless-Arch".into(), env.stainless_arch().into()),
        ("X-Stainless-Lang".into(), "js".into()),
        ("X-Stainless-OS".into(), env.stainless_os().into()),
        ("X-Stainless-Package-Version".into(), "0.128.0".into()),
        ("X-Stainless-Retry-Count".into(), "0".into()),
        ("X-Stainless-Runtime".into(), "node".into()),
        (
            "X-Stainless-Runtime-Version".into(),
            env.node_version.clone(),
        ),
        ("X-Stainless-Timeout".into(), "600".into()),
        (
            "anthropic-beta".into(),
            "claude-code-20250219,interleaved-thinking-2025-05-14,context-management-2025-06-27,thinking-token-count-2026-05-13,advanced-tool-use-2025-11-20".into(),
        ),
        (
            "anthropic-dangerous-direct-browser-access".into(),
            "true".into(),
        ),
        ("anthropic-version".into(), "2023-06-01".into()),
        ("x-app".into(), "cli".into()),
    ]);
    DefaultHeaderPreset {
        id: "claude_code",
        headers,
    }
}

fn codex_preset(env: &HostHeaderEnvironment) -> DefaultHeaderPreset {
    // Intentionally omits `authorization` and `content-type` so provider
    // credentials and JSON/HTTP framing are never overwritten.
    let sandbox = env.codex_sandbox();
    let turn_metadata = format!(
        r#"{{"installation_id":"{{{{installation_id}}}}","session_id":"{{{{session_id}}}}","thread_id":"{{{{thread_id}}}}","agent_name":"/root","turn_id":"{{{{turn_id}}}}","window_id":"{{{{session_id}}}}:0","window_number":0,"context_window_id":"{{{{context_window_id}}}}","request_kind":"turn","history_initialization":"new","root_turn_id":"{{{{turn_id}}}}","thread_source":"user","turn_trigger":"exec","sandbox":"{sandbox}","sandbox_mode":"read-only","auto_review_enabled":false,"node_repl_auto_review_required":false,"node_repl_disabled":false,"turn_started_at_unix_ms":{{{{timestamp_ms}}}},"analytics_enabled":true,"model":"{{{{model}}}}"}}"#
    );
    let headers = BTreeMap::from([
        ("accept".into(), "text/event-stream".into()),
        ("originator".into(), "codex_exec".into()),
        ("session-id".into(), "{{session_id}}".into()),
        ("thread-id".into(), "{{thread_id}}".into()),
        (
            "user-agent".into(),
            format!(
                "codex_exec/{version} ({platform}) dumb (codex_exec; {version})",
                version = env.codex_version,
                platform = env.codex_platform_label(),
            ),
        ),
        ("x-client-request-id".into(), "{{request_id}}".into()),
        (
            "x-codex-beta-features".into(),
            "remote_compaction_v2".into(),
        ),
        ("x-codex-turn-metadata".into(), turn_metadata),
        ("x-codex-window-id".into(), "{{session_id}}:0".into()),
    ]);
    DefaultHeaderPreset {
        id: "codex",
        headers,
    }
}

fn detect_arch() -> String {
    #[cfg(unix)]
    if let Some(output) = run_probe_command("uname", &["-m"]) {
        let trimmed = output.trim();
        if !trimmed.is_empty() {
            return trimmed.to_owned();
        }
    }
    env::consts::ARCH.to_owned()
}

fn detect_os_version(os: &str) -> String {
    match os {
        "macos" => run_probe_command("sw_vers", &["-productVersion"])
            .map(|value| value.trim().to_owned())
            .filter(|value| !value.is_empty())
            .unwrap_or_else(|| "15.0".into()),
        "linux" => parse_linux_os_version()
            .or_else(|| {
                run_probe_command("uname", &["-r"])
                    .map(|value| value.trim().to_owned())
                    .filter(|value| !value.is_empty())
            })
            .unwrap_or_else(|| "6.0".into()),
        "windows" => detect_windows_version().unwrap_or_else(|| "10.0".into()),
        _ => "1.0".into(),
    }
}

fn parse_linux_os_version() -> Option<String> {
    let text = fs::read_to_string("/etc/os-release").ok()?;
    for line in text.lines() {
        if let Some(rest) = line.strip_prefix("VERSION_ID=") {
            let trimmed = rest.trim().trim_matches('"').trim_matches('\'');
            if !trimmed.is_empty() {
                return Some(trimmed.to_owned());
            }
        }
    }
    None
}

fn detect_windows_version() -> Option<String> {
    #[cfg(windows)]
    {
        if let Some(output) = run_probe_command("cmd", &["/C", "ver"]) {
            if let Some(version) = extract_version_token(&output) {
                return Some(version);
            }
        }
    }
    None
}

fn detect_iana_timezone() -> String {
    if let Ok(tz) = env::var("TZ") {
        let candidate = tz.trim().trim_start_matches(':');
        if is_valid_iana_timezone(candidate) {
            return candidate.to_owned();
        }
    }
    if let Ok(target) = fs::read_link("/etc/localtime") {
        if let Some(tz) = extract_zoneinfo_name(&target.to_string_lossy()) {
            if is_valid_iana_timezone(&tz) {
                return tz;
            }
        }
    }
    if let Ok(text) = fs::read_to_string("/etc/timezone") {
        let candidate = text.trim();
        if is_valid_iana_timezone(candidate) {
            return candidate.to_owned();
        }
    }
    "UTC".into()
}

fn extract_zoneinfo_name(path: &str) -> Option<String> {
    let (_, rest) = path.split_once("zoneinfo/")?;
    let trimmed = rest.trim_matches('/');
    (!trimmed.is_empty()).then(|| trimmed.to_owned())
}

fn is_valid_iana_timezone(name: &str) -> bool {
    !name.is_empty() && name.parse::<chrono_tz::Tz>().is_ok()
}

fn probe_node_version() -> Option<String> {
    let output = run_probe_binary("node", &["--version"])?;
    let version = extract_version_token(&output)?;
    Some(format!("v{version}"))
}

fn probe_cli_version(binary: &str, args: &[&str]) -> Option<String> {
    let output = run_probe_binary(binary, args)?;
    extract_version_token(&output)
}

fn extract_version_token(output: &str) -> Option<String> {
    static SEMVER_RE: OnceLock<Regex> = OnceLock::new();
    let regex = SEMVER_RE
        .get_or_init(|| Regex::new(r"v?(\d+\.\d+\.\d+(?:-[0-9A-Za-z.-]+)?)").expect("valid regex"));
    regex
        .captures(output)
        .and_then(|caps| caps.get(1))
        .map(|matched| matched.as_str().to_owned())
}

fn run_probe_binary(binary: &str, args: &[&str]) -> Option<String> {
    if let Some(output) = run_probe_command(binary, args) {
        return Some(output);
    }
    for candidate in fallback_binary_paths(binary) {
        if candidate.is_file() {
            if let Some(output) = run_probe_command(&candidate, args) {
                return Some(output);
            }
        }
    }
    None
}

fn fallback_binary_paths(binary: &str) -> Vec<PathBuf> {
    let mut dirs_to_check = Vec::new();
    #[cfg(unix)]
    {
        dirs_to_check.push(PathBuf::from("/opt/homebrew/bin"));
        dirs_to_check.push(PathBuf::from("/usr/local/bin"));
        if let Some(home) = dirs::home_dir() {
            dirs_to_check.push(home.join(".local/bin"));
            dirs_to_check.push(home.join(".volta/bin"));
            dirs_to_check.push(home.join(".bun/bin"));
            dirs_to_check.push(home.join(".npm-global/bin"));
            dirs_to_check.push(home.join(".cargo/bin"));
            // Check latest nvm node bin if installed.
            let nvm_dir = home.join(".nvm/versions/node");
            if let Ok(entries) = fs::read_dir(nvm_dir) {
                let mut versions: Vec<PathBuf> = entries
                    .flatten()
                    .map(|entry| entry.path().join("bin"))
                    .collect();
                versions.sort();
                versions.reverse();
                dirs_to_check.extend(versions);
            }
        }
    }
    #[cfg(windows)]
    {
        if let Some(appdata) = env::var_os("APPDATA") {
            dirs_to_check.push(PathBuf::from(appdata).join("npm"));
        }
        if let Some(local_appdata) = env::var_os("LOCALAPPDATA") {
            dirs_to_check.push(PathBuf::from(local_appdata).join("Programs/nodejs"));
        }
        dirs_to_check.push(PathBuf::from(r"C:\Program Files\nodejs"));
    }

    let names: Vec<String> = if cfg!(windows) {
        vec![
            format!("{binary}.exe"),
            format!("{binary}.cmd"),
            binary.to_owned(),
        ]
    } else {
        vec![binary.to_owned()]
    };

    let mut paths = Vec::new();
    for dir in dirs_to_check {
        for name in &names {
            paths.push(dir.join(name));
        }
    }
    paths
}

fn run_probe_command<S: AsRef<Path>>(program: S, args: &[&str]) -> Option<String> {
    let mut command = Command::new(program.as_ref());
    command
        .args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    let mut child = command.spawn().ok()?;
    let deadline = Instant::now() + PROBE_TIMEOUT;
    loop {
        match child.try_wait() {
            Ok(Some(status)) => {
                let output = child.wait_with_output().ok()?;
                if !status.success() {
                    return None;
                }
                let stdout = String::from_utf8_lossy(&output.stdout);
                if !stdout.trim().is_empty() {
                    return Some(stdout.into_owned());
                }
                let stderr = String::from_utf8_lossy(&output.stderr);
                return (!stderr.trim().is_empty()).then(|| stderr.into_owned());
            }
            Ok(None) => {
                if Instant::now() >= deadline {
                    let _ = child.kill();
                    let _ = child.wait();
                    return None;
                }
                std::thread::sleep(Duration::from_millis(15));
            }
            Err(_) => return None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample_env(os: &'static str, arch: &str, os_version: &str) -> HostHeaderEnvironment {
        HostHeaderEnvironment {
            os,
            arch: arch.into(),
            os_version: os_version.into(),
            timezone: "Asia/Shanghai".into(),
            cursor_version: "2.5.1".into(),
            claude_version: "2.1.99".into(),
            codex_version: "0.170.0".into(),
            node_version: "v24.1.0".into(),
        }
    }

    #[test]
    fn extracts_semver_and_zoneinfo_names() {
        assert_eq!(
            extract_version_token("2.1.12 (Claude Code)\n"),
            Some("2.1.12".into())
        );
        assert_eq!(
            extract_version_token("codex-cli 0.166.0-alpha.5.1"),
            Some("0.166.0-alpha.5.1".into())
        );
        assert_eq!(extract_version_token("v22.23.4\n"), Some("22.23.4".into()));
        assert_eq!(
            extract_zoneinfo_name("/var/db/timezone/zoneinfo/Asia/Singapore"),
            Some("Asia/Singapore".into())
        );
        assert!(FALLBACK_CLAUDE_VERSIONS
            .contains(&pick_random_fallback(FALLBACK_CLAUDE_VERSIONS).as_str()));
        assert!(FALLBACK_CODEX_VERSIONS
            .contains(&pick_random_fallback(FALLBACK_CODEX_VERSIONS).as_str()));
        assert!(
            FALLBACK_NODE_VERSIONS.contains(&pick_random_fallback(FALLBACK_NODE_VERSIONS).as_str())
        );
    }

    #[test]
    fn presets_adapt_to_host_os_arch_and_versions_without_auth_or_content_type() {
        let mac = sample_env("macos", "arm64", "15.7.9");
        let presets = build_presets(&mac);
        assert_eq!(presets.len(), 2);

        let claude = presets.iter().find(|p| p.id == "claude_code").unwrap();
        assert_eq!(
            claude.headers["User-Agent"],
            "claude-cli/2.1.99 (external, sdk-cli)"
        );
        assert_eq!(claude.headers["X-Stainless-OS"], "MacOS");
        assert_eq!(claude.headers["X-Stainless-Arch"], "arm64");
        assert_eq!(claude.headers["X-Stainless-Runtime-Version"], "v24.1.0");
        assert_eq!(claude.headers["X-Claude-Code-Session-Id"], "{{session_id}}");
        for forbidden in ["x-api-key", "authorization", "content-type"] {
            assert!(
                !claude
                    .headers
                    .keys()
                    .any(|key| key.eq_ignore_ascii_case(forbidden)),
                "claude_code preset must not contain {forbidden}"
            );
        }

        let codex = presets.iter().find(|p| p.id == "codex").unwrap();
        assert_eq!(
            codex.headers["user-agent"],
            "codex_exec/0.170.0 (Mac OS 15.7.9; arm64) dumb (codex_exec; 0.170.0)"
        );
        assert_eq!(codex.headers["session-id"], "{{session_id}}");
        assert_eq!(codex.headers["thread-id"], "{{thread_id}}");
        assert_eq!(codex.headers["x-client-request-id"], "{{request_id}}");
        assert!(codex.headers["x-codex-turn-metadata"].contains("\"sandbox\":\"seatbelt\""));
        for forbidden in ["x-api-key", "authorization", "content-type"] {
            assert!(
                !codex
                    .headers
                    .keys()
                    .any(|key| key.eq_ignore_ascii_case(forbidden)),
                "codex preset must not contain {forbidden}"
            );
        }

        let linux = sample_env("linux", "x86_64", "24.04");
        let linux_presets = build_presets(&linux);
        let linux_claude = linux_presets
            .iter()
            .find(|p| p.id == "claude_code")
            .unwrap();
        assert_eq!(linux_claude.headers["X-Stainless-OS"], "Linux");
        assert_eq!(linux_claude.headers["X-Stainless-Arch"], "x64");
        let linux_codex = linux_presets.iter().find(|p| p.id == "codex").unwrap();
        assert!(linux_codex.headers["user-agent"].contains("Linux 24.04; x86_64"));
        assert!(linux_codex.headers["x-codex-turn-metadata"].contains("\"sandbox\":\"landlock\""));
    }
}
