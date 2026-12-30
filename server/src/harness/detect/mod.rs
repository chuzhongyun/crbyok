//! Lightweight local runtime detection for Codex and Claude Code (CLI, Desktop, IDE extensions).
mod linux;
mod windows;

use std::{
    cmp::Ordering,
    env, fs,
    io::Read,
    path::{Path, PathBuf},
    process::{Command, Stdio},
    thread,
    time::{Duration, Instant},
};

use control_api::{ClientRuntimeKind, ClientRuntimePresence};
use parking_lot::Mutex;

const CACHE_TTL: Duration = Duration::from_secs(15);
const CLI_VERSION_TIMEOUT: Duration = Duration::from_secs(3);

#[derive(Default)]
struct DetectionCache {
    codex: Option<(Instant, Vec<ClientRuntimePresence>)>,
    claude_code: Option<(Instant, Vec<ClientRuntimePresence>)>,
}

static CACHE: Mutex<DetectionCache> = Mutex::new(DetectionCache {
    codex: None,
    claude_code: None,
});

pub(crate) fn detect_codex_runtimes(force_refresh: bool) -> Vec<ClientRuntimePresence> {
    if !force_refresh {
        if let Some((at, cached)) = CACHE.lock().codex.as_ref() {
            if at.elapsed() < CACHE_TTL {
                return cached.clone();
            }
        }
    }
    let runtimes = probe_codex_runtimes();
    CACHE.lock().codex = Some((Instant::now(), runtimes.clone()));
    runtimes
}

pub(crate) fn detect_claude_code_runtimes(force_refresh: bool) -> Vec<ClientRuntimePresence> {
    if !force_refresh {
        if let Some((at, cached)) = CACHE.lock().claude_code.as_ref() {
            if at.elapsed() < CACHE_TTL {
                return cached.clone();
            }
        }
    }
    let runtimes = probe_claude_code_runtimes();
    CACHE.lock().claude_code = Some((Instant::now(), runtimes.clone()));
    runtimes
}

fn probe_codex_runtimes() -> Vec<ClientRuntimePresence> {
    let search_dirs = build_cli_search_dirs(&[]);
    let desktop = find_codex_desktop_app(&search_dirs);
    let (cli_path, cli_version, cli_note) = match find_executable("codex", &search_dirs) {
        Some(path) => {
            let ver = read_cli_version(&path, &search_dirs);
            (Some(path), ver, None)
        }
        None => match find_bundled_codex_cli(desktop.as_ref().map(|d| d.path.as_path())) {
            Some((path, ver)) => {
                let resolved_ver = ver.or_else(|| read_cli_version(&path, &search_dirs));
                (Some(path), resolved_ver, None)
            }
            None => match find_codex_config_dir() {
                Some(dir) => (Some(dir), None, Some("config_only".into())),
                None => (None, None, None),
            },
        },
    };
    let extension_path = find_ide_extension("openai.chatgpt-");

    vec![
        ClientRuntimePresence {
            kind: ClientRuntimeKind::Cli,
            label: "Codex CLI".into(),
            installed: cli_path.is_some(),
            version: cli_version,
            path: cli_path.map(|path| path.display().to_string()),
            note: cli_note,
        },
        ClientRuntimePresence {
            kind: ClientRuntimeKind::Desktop,
            label: "Codex App".into(),
            installed: desktop.is_some(),
            version: desktop.as_ref().and_then(|d| d.version.clone()),
            path: desktop.map(|d| d.path.display().to_string()),
            note: Some("desktop_shared_config".into()),
        },
        ClientRuntimePresence {
            kind: ClientRuntimeKind::Extension,
            label: "Codex IDE Extension".into(),
            installed: extension_path.is_some(),
            version: extension_path
                .as_deref()
                .and_then(extract_extension_version),
            path: extension_path.map(|path| path.display().to_string()),
            note: None,
        },
    ]
}

fn probe_claude_code_runtimes() -> Vec<ClientRuntimePresence> {
    let mut extra = Vec::new();
    if let Some(home) = dirs::home_dir() {
        extra.push(home.join(".claude/local"));
        extra.push(home.join(".claude/local/node_modules/.bin"));
        collect_versioned_bins(&home.join(".local/share/claude/versions"), None, &mut extra);
    }
    if cfg!(target_os = "linux") {
        if let Some(xdg_versions) = linux::host_claude_native_versions_dir() {
            collect_versioned_bins(&xdg_versions, None, &mut extra);
        }
    }
    let search_dirs = build_cli_search_dirs(&extra);
    let (cli_path, cli_version, cli_note) = match find_executable("claude", &search_dirs) {
        Some(path) => {
            let ver = read_cli_version(&path, &search_dirs);
            (Some(path), ver, None)
        }
        None => match find_claude_native_binary() {
            Some((path, ver)) => (Some(path), ver, None),
            None => match find_claude_config_dir() {
                Some(dir) => (Some(dir), None, Some("config_only".into())),
                None => (None, None, None),
            },
        },
    };
    let extension_path = find_ide_extension("anthropic.claude-code-");
    let desktop = find_claude_desktop_app(&search_dirs);

    vec![
        ClientRuntimePresence {
            kind: ClientRuntimeKind::Cli,
            label: "Claude Code CLI".into(),
            installed: cli_path.is_some(),
            version: cli_version,
            path: cli_path.map(|path| path.display().to_string()),
            note: cli_note,
        },
        ClientRuntimePresence {
            kind: ClientRuntimeKind::Desktop,
            label: "Claude Desktop".into(),
            installed: desktop.is_some(),
            version: desktop.as_ref().and_then(|d| d.version.clone()),
            path: desktop.map(|d| d.path.display().to_string()),
            note: Some("claude_desktop_isolation_hint".into()),
        },
        ClientRuntimePresence {
            kind: ClientRuntimeKind::Extension,
            label: "Claude Code IDE Extension".into(),
            installed: extension_path.is_some(),
            version: extension_path
                .as_deref()
                .and_then(extract_extension_version),
            path: extension_path.map(|path| path.display().to_string()),
            note: None,
        },
    ]
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct DetectedApp {
    pub(super) path: PathBuf,
    pub(super) version: Option<String>,
}

fn build_cli_search_dirs(extra: &[PathBuf]) -> Vec<PathBuf> {
    let mut dirs = Vec::new();
    let mut push_unique = |dir: PathBuf| {
        if !dir.as_os_str().is_empty() && !dirs.contains(&dir) {
            dirs.push(dir);
        }
    };
    if let Some(path_var) = env::var_os("PATH") {
        for dir in env::split_paths(&path_var) {
            push_unique(dir);
        }
    }
    if cfg!(windows) {
        for dir in windows::host_cli_search_dirs() {
            push_unique(dir);
        }
    }
    for dir in extra {
        push_unique(dir.clone());
    }
    if cfg!(target_os = "macos") {
        push_unique(PathBuf::from("/opt/homebrew/bin"));
        push_unique(PathBuf::from("/usr/local/bin"));
    } else if cfg!(unix) {
        push_unique(PathBuf::from("/usr/local/bin"));
        push_unique(PathBuf::from("/usr/bin"));
    }
    if let Some(home) = dirs::home_dir() {
        for rel in [
            ".local/bin",
            "bin",
            ".cargo/bin",
            ".bun/bin",
            ".volta/bin",
            ".npm-global/bin",
            ".pnpm-global/bin",
            ".yarn/bin",
            ".asdf/shims",
            ".mise/shims",
            ".local/share/mise/shims",
            ".nodenv/shims",
        ] {
            push_unique(home.join(rel));
        }
        if cfg!(target_os = "macos") {
            push_unique(home.join("Library/pnpm"));
        }
        // Scan nvm / fnm installed Node versions (newest first) so GUI apps
        // launched without shell profiles still discover npm-installed CLIs.
        let mut version_bins = Vec::new();
        collect_versioned_bins(
            &home.join(".nvm/versions/node"),
            Some("bin"),
            &mut version_bins,
        );
        collect_versioned_bins(
            &home.join("Library/Application Support/fnm/node-versions"),
            Some("installation/bin"),
            &mut version_bins,
        );
        collect_versioned_bins(
            &home.join(".local/share/fnm/node-versions"),
            Some("installation/bin"),
            &mut version_bins,
        );
        for dir in version_bins {
            push_unique(dir);
        }
    }
    dirs
}

pub(super) fn collect_versioned_bins(root: &Path, sub_rel: Option<&str>, out: &mut Vec<PathBuf>) {
    let Ok(entries) = fs::read_dir(root) else {
        return;
    };
    let mut children: Vec<PathBuf> = entries.flatten().map(|entry| entry.path()).collect();
    children.sort_by(|a, b| compare_path_versions(b, a));
    for child in children {
        let candidate = match sub_rel {
            Some(rel) => child.join(rel),
            None => child,
        };
        if candidate.is_dir() {
            out.push(candidate);
        }
    }
}

fn compare_path_versions(a: &Path, b: &Path) -> Ordering {
    let a_name = a.file_name().and_then(|n| n.to_str()).unwrap_or("");
    let b_name = b.file_name().and_then(|n| n.to_str()).unwrap_or("");
    compare_version_names(a_name, b_name)
}

fn compare_version_names(a: &str, b: &str) -> Ordering {
    let parse_nums = |s: &str| -> Option<Vec<u64>> {
        let trimmed = s.strip_prefix('v').unwrap_or(s);
        let nums: Option<Vec<u64>> = trimmed.split('.').map(|p| p.parse::<u64>().ok()).collect();
        nums.filter(|v| !v.is_empty())
    };
    match (parse_nums(a), parse_nums(b)) {
        (Some(va), Some(vb)) => va.cmp(&vb),
        _ => a.cmp(b),
    }
}

fn find_executable(name: &str, search_dirs: &[PathBuf]) -> Option<PathBuf> {
    find_executable_in_dirs(name, search_dirs, cfg!(windows))
}

pub(super) fn find_executable_in_dirs(
    name: &str,
    search_dirs: &[PathBuf],
    is_windows: bool,
) -> Option<PathBuf> {
    let candidates: Vec<String> = if is_windows {
        // Prefer `.exe` > `.cmd` > `.bat` and avoid directly invoking `.ps1` or extensionless shims.
        vec![
            format!("{name}.exe"),
            format!("{name}.cmd"),
            format!("{name}.bat"),
        ]
    } else {
        vec![name.to_owned()]
    };
    for dir in search_dirs {
        for candidate in &candidates {
            let full = dir.join(candidate);
            if full.is_file() {
                return Some(full);
            }
        }
    }
    None
}

fn read_cli_version(path: &Path, search_dirs: &[PathBuf]) -> Option<String> {
    read_cli_version_with_timeout(path, search_dirs, CLI_VERSION_TIMEOUT)
}

fn read_cli_version_with_timeout(
    path: &Path,
    search_dirs: &[PathBuf],
    timeout: Duration,
) -> Option<String> {
    let mut cmd = Command::new(path);
    cmd.arg("--version")
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null());
    if !search_dirs.is_empty() {
        if let Ok(joined) = env::join_paths(search_dirs) {
            cmd.env("PATH", joined);
        }
    }
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        cmd.creation_flags(CREATE_NO_WINDOW);
    }

    let mut child = cmd.spawn().ok()?;
    let stdout_handle = child.stdout.take().map(|mut pipe| {
        thread::spawn(move || {
            let mut buf = Vec::new();
            let _ = pipe.read_to_end(&mut buf);
            buf
        })
    });

    let deadline = Instant::now() + timeout;
    let status = loop {
        match child.try_wait() {
            Ok(Some(status)) => break status,
            Ok(None) => {
                if Instant::now() >= deadline {
                    let _ = child.kill();
                    let _ = child.wait();
                    return None;
                }
                thread::sleep(Duration::from_millis(25));
            }
            Err(_) => {
                let _ = child.kill();
                let _ = child.wait();
                return None;
            }
        }
    };

    if !status.success() {
        return None;
    }
    let output_bytes = stdout_handle
        .and_then(|handle| handle.join().ok())
        .unwrap_or_default();
    let text = String::from_utf8_lossy(&output_bytes);
    let line = text
        .lines()
        .map(str::trim)
        .find(|line| !line.is_empty())?
        .to_owned();
    Some(line)
}

fn find_codex_desktop_app(search_dirs: &[PathBuf]) -> Option<DetectedApp> {
    if cfg!(target_os = "macos") {
        let mut candidates = vec![
            PathBuf::from("/Applications/Codex.app"),
            PathBuf::from("/Applications/ChatGPT.app"),
        ];
        if let Some(home) = dirs::home_dir() {
            candidates.push(home.join("Applications/Codex.app"));
            candidates.push(home.join("Applications/ChatGPT.app"));
        }
        for app in candidates {
            if !app.is_dir() {
                continue;
            }
            let is_codex_bundle = app
                .file_name()
                .and_then(|n| n.to_str())
                .is_some_and(|n| n.eq_ignore_ascii_case("Codex.app"))
                || app.join("Contents/Resources/codex-cli").is_dir()
                || read_macos_plist_string(&app.join("Contents/Info.plist"), "CFBundleIdentifier")
                    .as_deref()
                    == Some("com.openai.codex");
            if is_codex_bundle {
                let version = read_macos_plist_string(
                    &app.join("Contents/Info.plist"),
                    "CFBundleShortVersionString",
                );
                return Some(DetectedApp { path: app, version });
            }
        }
    } else if cfg!(windows) {
        return windows::detect_host_codex_desktop();
    } else if cfg!(target_os = "linux") {
        return linux::detect_host_codex_desktop(search_dirs);
    }
    None
}

fn find_bundled_codex_cli(desktop_app: Option<&Path>) -> Option<(PathBuf, Option<String>)> {
    if cfg!(target_os = "macos") {
        let app = desktop_app?;
        let codex_cli_dir = app.join("Contents/Resources/codex-cli");
        let pkg_json = codex_cli_dir.join("codex-package.json");
        let (entrypoint, version) = read_codex_package_meta(&pkg_json);
        let bin = codex_cli_dir.join(entrypoint.as_deref().unwrap_or("bin/codex"));
        if bin.is_file() {
            return Some((bin, version));
        }
        return None;
    }
    if cfg!(windows) {
        return windows::find_bundled_codex_cli_windows(desktop_app?);
    }
    if cfg!(target_os = "linux") {
        return linux::find_host_bundled_codex_cli(desktop_app);
    }
    None
}

pub(super) fn read_codex_package_meta(path: &Path) -> (Option<String>, Option<String>) {
    let Ok(raw) = fs::read_to_string(path) else {
        return (None, None);
    };
    let Ok(val) = serde_json::from_str::<serde_json::Value>(&raw) else {
        return (None, None);
    };
    let entrypoint = val
        .get("entrypoint")
        .and_then(serde_json::Value::as_str)
        .map(str::to_owned);
    let version = val
        .get("version")
        .and_then(serde_json::Value::as_str)
        .map(str::to_owned);
    (entrypoint, version)
}

fn find_codex_config_dir() -> Option<PathBuf> {
    let config = super::codex::config_path().ok()?;
    if config.is_file() {
        return Some(config);
    }
    let dir = config.parent()?;
    dir.is_dir().then(|| dir.to_path_buf())
}

fn find_claude_native_binary() -> Option<(PathBuf, Option<String>)> {
    if cfg!(target_os = "linux") {
        if let Some(xdg_dir) = linux::host_claude_native_versions_dir() {
            if let Some(found) = find_claude_native_binary_in(&xdg_dir) {
                return Some(found);
            }
        }
    }
    let home = dirs::home_dir()?;
    find_claude_native_binary_in(&home.join(".local/share/claude/versions"))
}

fn find_claude_native_binary_in(versions_dir: &Path) -> Option<(PathBuf, Option<String>)> {
    let entries = fs::read_dir(versions_dir).ok()?;
    let mut files: Vec<PathBuf> = entries
        .flatten()
        .map(|entry| entry.path())
        .filter(|path| path.is_file())
        .collect();
    files.sort_by(|a, b| compare_path_versions(a, b));
    let latest = files.pop()?;
    let ver = latest
        .file_name()
        .and_then(|n| n.to_str())
        .map(str::to_owned);
    Some((latest, ver))
}

fn find_claude_config_dir() -> Option<PathBuf> {
    let settings = super::claude_code::settings_path().ok()?;
    if settings.is_file() {
        return Some(settings);
    }
    let dir = settings.parent()?;
    if dir.join("sessions").is_dir() || dir.join("projects").is_dir() {
        return Some(dir.to_path_buf());
    }
    None
}

fn find_claude_desktop_app(search_dirs: &[PathBuf]) -> Option<DetectedApp> {
    if cfg!(target_os = "macos") {
        let mut candidates = vec![PathBuf::from("/Applications/Claude.app")];
        if let Some(home) = dirs::home_dir() {
            candidates.push(home.join("Applications/Claude.app"));
        }
        for app in candidates {
            if app.is_dir() {
                let version = read_macos_plist_string(
                    &app.join("Contents/Info.plist"),
                    "CFBundleShortVersionString",
                );
                return Some(DetectedApp { path: app, version });
            }
        }
        if let Some(home) = dirs::home_dir() {
            let desktop_cfg =
                home.join("Library/Application Support/Claude/claude_desktop_config.json");
            if desktop_cfg.is_file() {
                return Some(DetectedApp {
                    path: desktop_cfg,
                    version: None,
                });
            }
        }
    } else if cfg!(windows) {
        return windows::detect_host_claude_desktop();
    } else if cfg!(target_os = "linux") {
        return linux::detect_host_claude_desktop(search_dirs);
    }
    None
}

fn find_ide_extension(prefix: &str) -> Option<PathBuf> {
    let home = dirs::home_dir()?;
    for root in [
        home.join(".vscode/extensions"),
        home.join(".cursor/extensions"),
        home.join(".vscode-insiders/extensions"),
        home.join(".antigravity-ide/extensions"),
        home.join(".windsurf/extensions"),
    ] {
        let Ok(entries) = fs::read_dir(&root) else {
            continue;
        };
        let mut matched: Vec<PathBuf> = entries
            .flatten()
            .map(|entry| entry.path())
            .filter(|path| {
                path.file_name()
                    .and_then(|name| name.to_str())
                    .is_some_and(|name| name.starts_with(prefix))
            })
            .collect();
        matched.sort();
        if let Some(latest) = matched.pop() {
            return Some(latest);
        }
    }
    None
}

fn extract_extension_version(path: &Path) -> Option<String> {
    let name = path.file_name()?.to_str()?;
    let version = name.rsplit('-').next()?;
    version
        .chars()
        .next()
        .is_some_and(|ch| ch.is_ascii_digit())
        .then(|| version.to_owned())
}

fn read_macos_plist_string(plist_path: &Path, key: &str) -> Option<String> {
    if !plist_path.is_file() {
        return None;
    }
    if let Ok(text) = fs::read_to_string(plist_path) {
        if let Some(value) = extract_xml_plist_string(&text, key) {
            return Some(value);
        }
    }
    #[cfg(target_os = "macos")]
    {
        let output = Command::new("/usr/libexec/PlistBuddy")
            .args(["-c", &format!("Print :{key}")])
            .arg(plist_path)
            .output()
            .ok()?;
        if output.status.success() {
            let value = String::from_utf8_lossy(&output.stdout).trim().to_owned();
            if !value.is_empty() {
                return Some(value);
            }
        }
    }
    None
}

fn extract_xml_plist_string(xml: &str, key: &str) -> Option<String> {
    let needle = format!("<key>{key}</key>");
    let after_key = xml.split_once(&needle)?.1;
    let after_open = after_key.split_once("<string>")?.1;
    let value = after_open.split_once("</string>")?.0.trim();
    (!value.is_empty()).then(|| value.to_owned())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_xml_plist_strings_and_codex_package_meta() {
        let plist = r#"<?xml version="1.0" encoding="UTF-8"?>
<plist version="1.0"><dict>
  <key>CFBundleIdentifier</key>
  <string>com.openai.codex</string>
  <key>CFBundleShortVersionString</key>
  <string>26.1209.41427</string>
</dict></plist>"#;
        assert_eq!(
            extract_xml_plist_string(plist, "CFBundleIdentifier").as_deref(),
            Some("com.openai.codex")
        );
        assert_eq!(
            extract_xml_plist_string(plist, "CFBundleShortVersionString").as_deref(),
            Some("26.1209.41427")
        );

        let dir = tempfile::tempdir().unwrap();
        let pkg = dir.path().join("codex-package.json");
        fs::write(&pkg, r#"{"version":"0.177.4","entrypoint":"bin/codex"}"#).unwrap();
        let (entry, ver) = read_codex_package_meta(&pkg);
        assert_eq!(entry.as_deref(), Some("bin/codex"));
        assert_eq!(ver.as_deref(), Some("0.177.4"));
    }

    #[test]
    fn windows_executable_lookup_prefers_exe_then_cmd_then_bat_and_skips_ps1() {
        let dir = tempfile::tempdir().unwrap();
        let search = vec![dir.path().to_path_buf()];

        // Only `.ps1` exists -> must NOT be matched on Windows.
        fs::write(dir.path().join("claude.ps1"), b"").unwrap();
        assert_eq!(find_executable_in_dirs("claude", &search, true), None);

        // `.bat` is matched when neither `.exe` nor `.cmd` exists.
        let bat = dir.path().join("claude.bat");
        fs::write(&bat, b"").unwrap();
        assert_eq!(find_executable_in_dirs("claude", &search, true), Some(bat));

        // `.cmd` beats `.bat`.
        let cmd = dir.path().join("claude.cmd");
        fs::write(&cmd, b"").unwrap();
        assert_eq!(find_executable_in_dirs("claude", &search, true), Some(cmd));

        // `.exe` beats `.cmd` and `.bat`.
        let exe = dir.path().join("claude.exe");
        fs::write(&exe, b"").unwrap();
        assert_eq!(find_executable_in_dirs("claude", &search, true), Some(exe));
    }

    #[test]
    fn picks_newest_numeric_claude_native_version() {
        let dir = tempfile::tempdir().unwrap();
        fs::write(dir.path().join("2.1.9"), b"").unwrap();
        fs::write(dir.path().join("2.1.10"), b"").unwrap();
        let (path, ver) = find_claude_native_binary_in(dir.path()).unwrap();
        assert_eq!(ver.as_deref(), Some("2.1.10"));
        assert_eq!(path, dir.path().join("2.1.10"));
    }

    #[cfg(unix)]
    #[test]
    fn read_cli_version_returns_output_and_aborts_on_timeout() {
        use std::os::unix::fs::PermissionsExt;

        let dir = tempfile::tempdir().unwrap();
        let fast = dir.path().join("fast-cli");
        fs::write(&fast, "#!/bin/sh\necho 'codex-cli 0.180.0'\n").unwrap();
        fs::set_permissions(&fast, fs::Permissions::from_mode(0o755)).unwrap();

        let ver = read_cli_version_with_timeout(&fast, &[], Duration::from_secs(2));
        assert_eq!(ver.as_deref(), Some("codex-cli 0.180.0"));

        let slow = dir.path().join("slow-cli");
        fs::write(&slow, "#!/bin/sh\nexec /bin/sleep 5\n").unwrap();
        fs::set_permissions(&slow, fs::Permissions::from_mode(0o755)).unwrap();

        let started = Instant::now();
        let timed_out = read_cli_version_with_timeout(&slow, &[], Duration::from_millis(120));
        assert_eq!(timed_out, None);
        assert!(started.elapsed() < Duration::from_secs(2));
    }
}
