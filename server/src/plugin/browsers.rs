//! Discovers installed browsers, maps per-plugin browser env overrides, and opens login URLs.
use std::path::{Path, PathBuf};

use serde::Serialize;

use crate::{Error, Result};

/// Sentinel value meaning "do not automatically open any browser from CR BYOK host".
pub const LOGIN_BROWSER_NONE: &str = "none";

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DetectedBrowser {
    pub id: String,
    pub name: String,
    pub path: String,
    pub chromium: bool,
}

/// Scans standard OS locations for installed browsers without spawning any subprocesses.
pub fn detect_installed_browsers() -> Vec<DetectedBrowser> {
    let mut found = Vec::new();
    let mut seen_paths = std::collections::HashSet::new();

    for candidate in platform_candidates() {
        if !candidate.path.exists() {
            continue;
        }
        let path_str = candidate.path.to_string_lossy().into_owned();
        if seen_paths.insert(path_str.clone()) {
            found.push(DetectedBrowser {
                id: candidate.id.to_owned(),
                name: candidate.name.to_owned(),
                path: path_str,
                chromium: candidate.chromium,
            });
        }
    }

    found
}

/// Resolves a configured browser path into a Chromium executable path suitable for
/// isolated-profile / CDP login inside community plugins. Returns `None` for `"none"`,
/// empty strings, or non-Chromium browsers (such as Safari / Firefox).
pub fn resolve_chromium_executable(configured: &str) -> Option<String> {
    let trimmed = configured.trim();
    if trimmed.is_empty() || trimmed.eq_ignore_ascii_case(LOGIN_BROWSER_NONE) {
        return None;
    }

    let path = Path::new(trimmed);
    if is_macos_app_bundle(path) {
        let app_name = path
            .file_stem()
            .and_then(|value| value.to_str())
            .unwrap_or_default();
        if !is_chromium_name(app_name) {
            return None;
        }
        return macos_bundle_executable(path).map(|exe| exe.to_string_lossy().into_owned());
    }

    let file_name = path
        .file_name()
        .and_then(|value| value.to_str())
        .unwrap_or_default();
    if !is_chromium_name(file_name) {
        return None;
    }
    Some(trimmed.to_owned())
}

/// Builds worker environment variables for a plugin's configured `login_browser`.
pub fn worker_browser_env(login_browser: Option<&str>) -> Vec<(&'static str, String)> {
    let Some(raw) = login_browser
        .map(str::trim)
        .filter(|value| !value.is_empty())
    else {
        return Vec::new();
    };
    if raw.eq_ignore_ascii_case(LOGIN_BROWSER_NONE) {
        return vec![("CRBYOK_LOGIN_BROWSER", LOGIN_BROWSER_NONE.to_owned())];
    }

    let mut env = vec![("CRBYOK_LOGIN_BROWSER", raw.to_owned())];
    if let Some(executable) = resolve_chromium_executable(raw) {
        env.push(("CRBYOK_LOGIN_BROWSER_EXECUTABLE", executable.clone()));
        // Forward to known community plugin env overrides when the chosen browser is Chromium.
        env.push(("MAGPIE_BROWSER", executable.clone()));
        env.push(("MAGPIE_OFFICEACE_BROWSER", executable.clone()));
        env.push(("MAGPIE_LINGXI_BROWSER", executable));
    }
    env
}

/// Opens an HTTP(S) login URL in the specified browser (or system default when `None`).
/// Passing `Some("none")` is an intentional no-op.
pub fn open_url_in_browser(url: &str, browser: Option<&str>) -> Result<()> {
    let parsed = url::Url::parse(url.trim())
        .map_err(|error| Error::Config(format!("invalid login URL: {error}")))?;
    if !matches!(parsed.scheme(), "http" | "https") {
        return Err(Error::Config(format!(
            "login URL must use http or https scheme, got '{}'",
            parsed.scheme()
        )));
    }
    let normalized_url = parsed.as_str();
    let configured = browser.map(str::trim).filter(|value| !value.is_empty());
    if configured.is_some_and(|value| value.eq_ignore_ascii_case(LOGIN_BROWSER_NONE)) {
        return Ok(());
    }

    spawn_browser(normalized_url, configured)
}

#[cfg(target_os = "macos")]
fn spawn_browser(url: &str, browser: Option<&str>) -> Result<()> {
    let mut command = std::process::Command::new("open");
    if let Some(target) = browser {
        let path = Path::new(target);
        if let Some(bundle) = enclosing_macos_app_bundle(path) {
            command.arg("-a").arg(bundle).arg(url);
        } else if path.is_file() {
            let mut direct = std::process::Command::new(path);
            direct
                .arg(url)
                .stdin(std::process::Stdio::null())
                .stdout(std::process::Stdio::null())
                .stderr(std::process::Stdio::null());
            direct.spawn().map_err(|error| {
                Error::Config(format!("failed to launch browser '{}': {error}", target))
            })?;
            return Ok(());
        } else {
            command.arg("-a").arg(target).arg(url);
        }
    } else {
        command.arg(url);
    }
    command
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null());
    let status = command.status().map_err(|error| {
        Error::Config(format!(
            "failed to open login URL in browser '{}': {error}",
            browser.unwrap_or("system default")
        ))
    })?;
    if !status.success() {
        return Err(Error::Config(format!(
            "browser '{}' failed to open login URL (exit status {status})",
            browser.unwrap_or("system default")
        )));
    }
    Ok(())
}

#[cfg(target_os = "windows")]
fn spawn_browser(url: &str, browser: Option<&str>) -> Result<()> {
    use std::os::windows::process::CommandExt;
    const CREATE_NO_WINDOW: u32 = 0x0800_0000;

    let mut command = match browser {
        Some(target) => {
            let mut cmd = std::process::Command::new(target);
            cmd.arg(url);
            cmd
        }
        None => {
            let mut cmd = std::process::Command::new("cmd");
            cmd.args(["/C", "start", "", url]);
            cmd
        }
    };
    command
        .creation_flags(CREATE_NO_WINDOW)
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null());
    command.spawn().map_err(|error| {
        Error::Config(format!(
            "failed to launch browser '{}': {error}",
            browser.unwrap_or("system default")
        ))
    })?;
    Ok(())
}

#[cfg(all(unix, not(target_os = "macos")))]
fn spawn_browser(url: &str, browser: Option<&str>) -> Result<()> {
    let mut command = match browser {
        Some(target) => {
            let mut cmd = std::process::Command::new(target);
            cmd.arg(url);
            cmd
        }
        None => {
            let mut cmd = std::process::Command::new("xdg-open");
            cmd.arg(url);
            cmd
        }
    };
    command
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null());
    command.spawn().map_err(|error| {
        Error::Config(format!(
            "failed to launch browser '{}': {error}",
            browser.unwrap_or("system default")
        ))
    })?;
    Ok(())
}

struct BrowserCandidate {
    id: &'static str,
    name: &'static str,
    path: PathBuf,
    chromium: bool,
}

#[cfg(target_os = "macos")]
fn platform_candidates() -> Vec<BrowserCandidate> {
    let apps: &[(&str, &str, &str, bool)] = &[
        ("chrome", "Google Chrome", "Google Chrome.app", true),
        ("safari", "Safari", "Safari.app", false),
        ("edge", "Microsoft Edge", "Microsoft Edge.app", true),
        ("arc", "Arc", "Arc.app", true),
        ("brave", "Brave Browser", "Brave Browser.app", true),
        ("vivaldi", "Vivaldi", "Vivaldi.app", true),
        ("chromium", "Chromium", "Chromium.app", true),
        ("firefox", "Firefox", "Firefox.app", false),
        ("opera", "Opera", "Opera.app", true),
        ("dia", "Dia", "Dia.app", true),
        ("zen", "Zen Browser", "Zen Browser.app", false),
    ];
    let mut roots = vec![PathBuf::from("/Applications")];
    if let Some(home) = dirs::home_dir() {
        roots.push(home.join("Applications"));
    }
    let mut candidates = Vec::new();
    for (id, name, bundle, chromium) in apps {
        for root in &roots {
            candidates.push(BrowserCandidate {
                id,
                name,
                path: root.join(bundle),
                chromium: *chromium,
            });
        }
    }
    candidates
}

#[cfg(target_os = "windows")]
fn platform_candidates() -> Vec<BrowserCandidate> {
    let mut roots = Vec::new();
    for key in ["PROGRAMFILES", "PROGRAMFILES(X86)", "LOCALAPPDATA"] {
        if let Some(dir) = std::env::var_os(key) {
            roots.push(PathBuf::from(dir));
        }
    }
    let rels: &[(&str, &str, &str, bool)] = &[
        (
            "chrome",
            "Google Chrome",
            r"Google\Chrome\Application\chrome.exe",
            true,
        ),
        (
            "edge",
            "Microsoft Edge",
            r"Microsoft\Edge\Application\msedge.exe",
            true,
        ),
        (
            "brave",
            "Brave Browser",
            r"BraveSoftware\Brave-Browser\Application\brave.exe",
            true,
        ),
        (
            "chromium",
            "Chromium",
            r"Chromium\Application\chrome.exe",
            true,
        ),
        (
            "vivaldi",
            "Vivaldi",
            r"Vivaldi\Application\vivaldi.exe",
            true,
        ),
        ("firefox", "Firefox", r"Mozilla Firefox\firefox.exe", false),
        ("opera", "Opera", r"Programs\Opera\opera.exe", true),
    ];
    let mut candidates = Vec::new();
    for (id, name, rel, chromium) in rels {
        for root in &roots {
            candidates.push(BrowserCandidate {
                id,
                name,
                path: root.join(rel),
                chromium: *chromium,
            });
        }
    }
    candidates
}

#[cfg(all(unix, not(target_os = "macos")))]
fn platform_candidates() -> Vec<BrowserCandidate> {
    let bins: &[(&str, &str, &str, bool)] = &[
        ("chrome", "Google Chrome", "google-chrome", true),
        (
            "chrome-stable",
            "Google Chrome",
            "google-chrome-stable",
            true,
        ),
        ("chromium", "Chromium", "chromium", true),
        ("chromium-browser", "Chromium", "chromium-browser", true),
        ("edge", "Microsoft Edge", "microsoft-edge", true),
        ("brave", "Brave Browser", "brave-browser", true),
        ("vivaldi", "Vivaldi", "vivaldi", true),
        ("firefox", "Firefox", "firefox", false),
        ("opera", "Opera", "opera", true),
    ];
    let mut dirs_to_search: Vec<PathBuf> = std::env::var_os("PATH")
        .map(|paths| std::env::split_paths(&paths).collect())
        .unwrap_or_default();
    for extra in ["/usr/bin", "/usr/local/bin", "/snap/bin"] {
        let path = PathBuf::from(extra);
        if !dirs_to_search.contains(&path) {
            dirs_to_search.push(path);
        }
    }
    let mut candidates = Vec::new();
    for (id, name, bin, chromium) in bins {
        for dir in &dirs_to_search {
            candidates.push(BrowserCandidate {
                id,
                name,
                path: dir.join(bin),
                chromium: *chromium,
            });
        }
    }
    candidates
}

fn is_macos_app_bundle(path: &Path) -> bool {
    path.extension()
        .and_then(|value| value.to_str())
        .is_some_and(|ext| ext.eq_ignore_ascii_case("app"))
}

#[cfg(target_os = "macos")]
fn enclosing_macos_app_bundle(path: &Path) -> Option<PathBuf> {
    if is_macos_app_bundle(path) {
        return Some(path.to_path_buf());
    }
    for ancestor in path.ancestors() {
        if is_macos_app_bundle(ancestor) {
            return Some(ancestor.to_path_buf());
        }
    }
    None
}

fn macos_bundle_executable(bundle: &Path) -> Option<PathBuf> {
    let macos_dir = bundle.join("Contents").join("MacOS");
    if let Some(stem) = bundle.file_stem() {
        let primary = macos_dir.join(stem);
        if primary.is_file() {
            return Some(primary);
        }
    }
    let entries = std::fs::read_dir(&macos_dir).ok()?;
    for entry in entries.flatten() {
        let path = entry.path();
        if path.is_file() {
            return Some(path);
        }
    }
    None
}

fn is_chromium_name(name: &str) -> bool {
    let lower = name.trim().to_ascii_lowercase();
    let stripped = lower.strip_suffix(".exe").unwrap_or(&lower);
    [
        "chrome",
        "google chrome",
        "google-chrome",
        "google-chrome-stable",
        "chromium",
        "chromium-browser",
        "msedge",
        "microsoft edge",
        "microsoft-edge",
        "brave",
        "brave browser",
        "brave-browser",
        "arc",
        "vivaldi",
        "opera",
        "dia",
        "360chrome",
        "360chromex",
        "360se",
        "qqbrowser",
        "quark",
    ]
    .iter()
    .any(|needle| stripped == *needle || stripped.contains(needle))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn worker_browser_env_forwards_chromium_and_skips_non_chromium_for_magpie() {
        assert!(worker_browser_env(None).is_empty());
        assert!(worker_browser_env(Some("   ")).is_empty());
        assert_eq!(
            worker_browser_env(Some("none")),
            vec![("CRBYOK_LOGIN_BROWSER", "none".to_owned())]
        );

        let chrome_env = worker_browser_env(Some("/usr/bin/google-chrome"));
        assert!(chrome_env.contains(&("CRBYOK_LOGIN_BROWSER", "/usr/bin/google-chrome".into())));
        assert!(chrome_env.contains(&("MAGPIE_OFFICEACE_BROWSER", "/usr/bin/google-chrome".into())));

        let firefox_env = worker_browser_env(Some("/Applications/Firefox.app"));
        assert_eq!(
            firefox_env,
            vec![("CRBYOK_LOGIN_BROWSER", "/Applications/Firefox.app".into())]
        );
    }

    #[test]
    fn resolve_chromium_executable_handles_macos_app_bundle() {
        let temp = tempfile::tempdir().unwrap();
        let bundle = temp.path().join("Google Chrome.app");
        let exe = bundle.join("Contents/MacOS/Google Chrome");
        std::fs::create_dir_all(exe.parent().unwrap()).unwrap();
        std::fs::write(&exe, b"bin").unwrap();

        assert_eq!(
            resolve_chromium_executable(bundle.to_str().unwrap()),
            Some(exe.to_string_lossy().into_owned())
        );

        let safari = temp.path().join("Safari.app");
        let safari_exe = safari.join("Contents/MacOS/Safari");
        std::fs::create_dir_all(safari_exe.parent().unwrap()).unwrap();
        std::fs::write(&safari_exe, b"bin").unwrap();
        assert_eq!(resolve_chromium_executable(safari.to_str().unwrap()), None);
    }

    #[test]
    fn open_url_rejects_non_http_schemes_and_ignores_none() {
        assert!(open_url_in_browser("javascript:alert(1)", None).is_err());
        assert!(open_url_in_browser("file:///etc/passwd", None).is_err());
        assert!(open_url_in_browser("https://example.com/auth", Some("none")).is_ok());
    }
}
