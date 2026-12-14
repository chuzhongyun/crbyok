//! Linux-specific detection helpers for Codex and Claude Code (CLI fallbacks,
//! `/usr/lib/chatgpt`, community desktop packages, and XDG `.desktop` entries).
//!
//! All parsers and directory probes accept an explicit `LinuxEnv` so unit tests
//! on macOS/Windows can verify every Linux branch against temporary fixtures.
use std::{
    collections::HashSet,
    env, fs,
    path::{Path, PathBuf},
};

use super::{find_executable_in_dirs, read_codex_package_meta, DetectedApp};

const DEFAULT_CODEX_LINUX_DIR: &str = "/usr/lib/chatgpt";
const DEFAULT_CLAUDE_LINUX_DIRS: &[&str] = &["/opt/Claude", "/usr/lib/claude-desktop"];

#[derive(Debug, Default, Clone)]
pub(super) struct LinuxEnv {
    pub home: Option<PathBuf>,
    pub xdg_data_home: Option<PathBuf>,
    pub xdg_data_dirs: Vec<PathBuf>,
    pub xdg_config_home: Option<PathBuf>,
    pub system_codex_dir: PathBuf,
    pub claude_app_dirs: Vec<PathBuf>,
}

impl LinuxEnv {
    pub(super) fn from_host() -> Self {
        let home = dirs::home_dir();
        let xdg_data_home =
            abs_env_path("XDG_DATA_HOME").or_else(|| home.as_ref().map(|h| h.join(".local/share")));
        let xdg_config_home =
            abs_env_path("XDG_CONFIG_HOME").or_else(|| home.as_ref().map(|h| h.join(".config")));
        let xdg_data_dirs = parse_xdg_data_dirs(env::var("XDG_DATA_DIRS").ok().as_deref());
        Self {
            home,
            xdg_data_home,
            xdg_data_dirs,
            xdg_config_home,
            system_codex_dir: PathBuf::from(DEFAULT_CODEX_LINUX_DIR),
            claude_app_dirs: DEFAULT_CLAUDE_LINUX_DIRS
                .iter()
                .map(PathBuf::from)
                .collect(),
        }
    }
}

fn abs_env_path(key: &str) -> Option<PathBuf> {
    let val = env::var_os(key)?;
    let path = PathBuf::from(val);
    path.is_absolute().then_some(path)
}

pub(super) fn parse_xdg_data_dirs(raw: Option<&str>) -> Vec<PathBuf> {
    let mut dirs = Vec::new();
    if let Some(raw) = raw {
        for part in raw.split(':') {
            let trimmed = part.trim();
            let path = PathBuf::from(trimmed);
            if !trimmed.is_empty() && path.is_absolute() && !dirs.contains(&path) {
                dirs.push(path);
            }
        }
    }
    if dirs.is_empty() {
        dirs.push(PathBuf::from("/usr/local/share"));
        dirs.push(PathBuf::from("/usr/share"));
    }
    dirs
}

/// Resolve `$XDG_DATA_HOME/claude/versions` (falling back to `~/.local/share/claude/versions`).
pub(super) fn claude_native_versions_dir(linux_env: &LinuxEnv) -> Option<PathBuf> {
    linux_env
        .xdg_data_home
        .as_ref()
        .map(|d| d.join("claude/versions"))
        .or_else(|| {
            linux_env
                .home
                .as_ref()
                .map(|h| h.join(".local/share/claude/versions"))
        })
}

/// Parse `"version"` from OpenAI's Linux package metadata JSON
/// (`/usr/lib/chatgpt/resources/linux-package-metadata.json`).
pub(super) fn parse_linux_package_version(json_str: &str) -> Option<String> {
    let value: serde_json::Value = serde_json::from_str(json_str).ok()?;
    let version = value.get("version")?.as_str()?.trim();
    (!version.is_empty()).then(|| version.to_owned())
}

#[derive(Debug, Default, PartialEq, Eq)]
pub(super) struct DesktopEntry {
    pub name: Option<String>,
    pub entry_type: Option<String>,
    pub exec: Option<String>,
    pub mime_types: Vec<String>,
    pub hidden: bool,
}

/// Parse the `[Desktop Entry]` section of a Freedesktop `.desktop` file.
pub(super) fn parse_desktop_entry(content: &str) -> DesktopEntry {
    let mut entry = DesktopEntry::default();
    let mut in_desktop_entry = false;

    for raw_line in content.lines() {
        let line = raw_line.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        if line.starts_with('[') {
            in_desktop_entry = line == "[Desktop Entry]";
            continue;
        }
        if !in_desktop_entry {
            continue;
        }
        let Some((key, value)) = line.split_once('=') else {
            continue;
        };
        let key = key.trim();
        let value = value.trim();
        match key {
            "Name" if entry.name.is_none() => entry.name = Some(value.to_owned()),
            "Type" if entry.entry_type.is_none() => entry.entry_type = Some(value.to_owned()),
            "Exec" if entry.exec.is_none() => entry.exec = Some(value.to_owned()),
            "Hidden" => entry.hidden = value.eq_ignore_ascii_case("true"),
            "MimeType" if entry.mime_types.is_empty() => {
                entry.mime_types = value
                    .split(';')
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .map(str::to_owned)
                    .collect();
            }
            _ => {}
        }
    }

    entry
}

/// Tokenize a `.desktop` `Exec=` line and return the target executable name/path,
/// skipping any leading `env VAR=val` wrapper and ignoring `%u`/`%f` field codes.
pub(super) fn extract_desktop_exec_program(exec: &str) -> Option<String> {
    let tokens = split_desktop_exec_tokens(exec);
    let mut iter = tokens.into_iter().peekable();

    if iter.peek().is_some_and(|tok| tok == "env") {
        iter.next();
        while iter
            .peek()
            .is_some_and(|tok| tok.contains('=') || tok.starts_with('-'))
        {
            iter.next();
        }
    }

    iter.find(|tok| !tok.is_empty() && !tok.starts_with('%'))
}

fn split_desktop_exec_tokens(exec: &str) -> Vec<String> {
    let mut tokens = Vec::new();
    let mut current = String::new();
    let mut quote: Option<char> = None;
    let mut chars = exec.chars().peekable();

    while let Some(ch) = chars.next() {
        match quote {
            Some(q) if ch == q => {
                quote = None;
            }
            Some('"') if ch == '\\' => {
                if let Some(next) = chars.next() {
                    current.push(next);
                }
            }
            Some(_) => current.push(ch),
            None => match ch {
                '"' | '\'' => quote = Some(ch),
                '\\' => {
                    if let Some(next) = chars.next() {
                        current.push(next);
                    }
                }
                c if c.is_whitespace() => {
                    if !current.is_empty() {
                        tokens.push(std::mem::take(&mut current));
                    }
                }
                c => current.push(c),
            },
        }
    }
    if !current.is_empty() {
        tokens.push(current);
    }
    tokens
}

pub(super) fn xdg_application_dirs(linux_env: &LinuxEnv) -> Vec<PathBuf> {
    let mut dirs = Vec::new();
    if let Some(data_home) = &linux_env.xdg_data_home {
        dirs.push(data_home.join("applications"));
    } else if let Some(home) = &linux_env.home {
        dirs.push(home.join(".local/share/applications"));
    }
    for data_dir in &linux_env.xdg_data_dirs {
        let app_dir = data_dir.join("applications");
        if !dirs.contains(&app_dir) {
            dirs.push(app_dir);
        }
    }
    dirs
}

fn scan_xdg_desktop_programs<F>(app_dirs: &[PathBuf], matcher: F) -> Vec<String>
where
    F: Fn(&DesktopEntry) -> bool,
{
    let mut seen_files = HashSet::new();
    let mut programs = Vec::new();

    for dir in app_dirs {
        let Ok(entries) = fs::read_dir(dir) else {
            continue;
        };
        let mut files: Vec<PathBuf> = entries
            .flatten()
            .map(|e| e.path())
            .filter(|p| {
                p.is_file()
                    && p.extension()
                        .and_then(|ext| ext.to_str())
                        .is_some_and(|ext| ext.eq_ignore_ascii_case("desktop"))
            })
            .collect();
        files.sort();

        for file in files {
            let Some(file_name) = file.file_name().and_then(|n| n.to_str()) else {
                continue;
            };
            // Desktop Entry Specification: first directory owning a filename wins
            // (including `Hidden=true`, which masks lower-priority system entries).
            if !seen_files.insert(file_name.to_owned()) {
                continue;
            }
            let Ok(content) = fs::read_to_string(&file) else {
                continue;
            };
            let parsed = parse_desktop_entry(&content);
            if parsed.hidden {
                continue;
            }
            if parsed
                .entry_type
                .as_deref()
                .is_some_and(|t| !t.eq_ignore_ascii_case("Application"))
            {
                continue;
            }
            if !matcher(&parsed) {
                continue;
            }
            if let Some(exec) = parsed.exec.as_deref() {
                if let Some(program) = extract_desktop_exec_program(exec) {
                    programs.push(program);
                }
            }
        }
    }

    programs
}

fn is_executable_file(path: &Path) -> bool {
    let Ok(meta) = fs::metadata(path) else {
        return false;
    };
    if !meta.is_file() {
        return false;
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        meta.permissions().mode() & 0o111 != 0
    }
    #[cfg(not(unix))]
    {
        true
    }
}

fn resolve_program_exists(program: &str, search_dirs: &[PathBuf]) -> Option<PathBuf> {
    let path = Path::new(program);
    if path.is_absolute() {
        return is_executable_file(path).then(|| path.to_path_buf());
    }
    find_executable_in_dirs(program, search_dirs, false)
}

pub(super) fn detect_codex_desktop_linux(
    linux_env: &LinuxEnv,
    search_dirs: &[PathBuf],
) -> Option<DetectedApp> {
    let codex_dir = &linux_env.system_codex_dir;
    let chatgpt_bin = codex_dir.join("ChatGPT");
    let metadata_path = codex_dir.join("resources/linux-package-metadata.json");
    if chatgpt_bin.is_file() || metadata_path.is_file() {
        let version = fs::read_to_string(&metadata_path)
            .ok()
            .and_then(|raw| parse_linux_package_version(&raw));
        let path = if chatgpt_bin.is_file() {
            chatgpt_bin
        } else {
            codex_dir.clone()
        };
        return Some(DetectedApp { path, version });
    }

    let app_dirs = xdg_application_dirs(linux_env);
    let programs = scan_xdg_desktop_programs(&app_dirs, |entry| {
        let name = entry.name.as_deref().unwrap_or("");
        let has_codex_scheme = entry
            .mime_types
            .iter()
            .any(|m| m.eq_ignore_ascii_case("x-scheme-handler/codex"));
        name.eq_ignore_ascii_case("Codex")
            || (name.eq_ignore_ascii_case("ChatGPT") && has_codex_scheme)
    });
    for program in programs {
        if let Some(resolved) = resolve_program_exists(&program, search_dirs) {
            return Some(DetectedApp {
                path: resolved,
                version: None,
            });
        }
    }

    None
}

/// Probe for the bundled `codex` CLI under Linux Codex App (`/usr/lib/chatgpt/resources/`).
pub(super) fn find_bundled_codex_cli_linux(
    desktop_path: Option<&Path>,
    system_codex_dir: &Path,
) -> Option<(PathBuf, Option<String>)> {
    let mut roots = Vec::new();
    if let Some(path) = desktop_path {
        let root = if path.is_file() {
            path.parent().unwrap_or(path)
        } else {
            path
        };
        roots.push(root.to_path_buf());
    }
    if !roots.iter().any(|r| r == system_codex_dir) {
        roots.push(system_codex_dir.to_path_buf());
    }

    for root in roots {
        let resources = root.join("resources");
        for meta_dir in [resources.join("codex-cli"), resources.clone()] {
            let pkg_json = meta_dir.join("codex-package.json");
            if pkg_json.is_file() {
                let (entrypoint, version) = read_codex_package_meta(&pkg_json);
                let bin = meta_dir.join(entrypoint.as_deref().unwrap_or("bin/codex"));
                if bin.is_file() {
                    return Some((bin, version));
                }
            }
        }
        for candidate in [
            resources.join("codex"),
            resources.join("bin/codex"),
            resources.join("codex-cli/bin/codex"),
        ] {
            if candidate.is_file() {
                return Some((candidate, None));
            }
        }
    }

    None
}

fn read_package_json_version(path: &Path) -> Option<String> {
    let raw = fs::read_to_string(path).ok()?;
    parse_linux_package_version(&raw)
}

pub(super) fn detect_claude_desktop_linux(
    linux_env: &LinuxEnv,
    search_dirs: &[PathBuf],
) -> Option<DetectedApp> {
    for dir in &linux_env.claude_app_dirs {
        for exe_name in ["claude-desktop", "claude", "Claude"] {
            let exe = dir.join(exe_name);
            if exe.is_file() {
                let version = read_package_json_version(&dir.join("resources/app/package.json"))
                    .or_else(|| read_package_json_version(&dir.join("package.json")));
                return Some(DetectedApp { path: exe, version });
            }
        }
    }

    let app_dirs = xdg_application_dirs(linux_env);
    let programs = scan_xdg_desktop_programs(&app_dirs, |entry| {
        let name = entry.name.as_deref().unwrap_or("");
        let name_matches =
            name.eq_ignore_ascii_case("Claude") || name.eq_ignore_ascii_case("Claude Desktop");
        let handles_claude_scheme = entry
            .mime_types
            .iter()
            .any(|m| m.eq_ignore_ascii_case("x-scheme-handler/claude"));
        name_matches && handles_claude_scheme
    });
    for program in programs {
        if let Some(resolved) = resolve_program_exists(&program, search_dirs) {
            return Some(DetectedApp {
                path: resolved,
                version: None,
            });
        }
    }

    let config_root = linux_env
        .xdg_config_home
        .clone()
        .or_else(|| linux_env.home.as_ref().map(|h| h.join(".config")));
    if let Some(cfg_root) = config_root {
        let cfg = cfg_root.join("Claude/claude_desktop_config.json");
        if cfg.is_file() {
            return Some(DetectedApp {
                path: cfg,
                version: None,
            });
        }
    }

    None
}

// ---------------------------------------------------------------------------
// Host entrypoints
// ---------------------------------------------------------------------------

pub(super) fn host_claude_native_versions_dir() -> Option<PathBuf> {
    claude_native_versions_dir(&LinuxEnv::from_host())
}

pub(super) fn detect_host_codex_desktop(search_dirs: &[PathBuf]) -> Option<DetectedApp> {
    detect_codex_desktop_linux(&LinuxEnv::from_host(), search_dirs)
}

pub(super) fn find_host_bundled_codex_cli(
    desktop_path: Option<&Path>,
) -> Option<(PathBuf, Option<String>)> {
    let linux_env = LinuxEnv::from_host();
    find_bundled_codex_cli_linux(desktop_path, &linux_env.system_codex_dir)
}

pub(super) fn detect_host_claude_desktop(search_dirs: &[PathBuf]) -> Option<DetectedApp> {
    detect_claude_desktop_linux(&LinuxEnv::from_host(), search_dirs)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn write_executable(path: &Path) {
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, "#!/bin/sh\n").unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mut perms = fs::metadata(path).unwrap().permissions();
            perms.set_mode(0o755);
            fs::set_permissions(path, perms).unwrap();
        }
    }

    #[test]
    fn parses_linux_package_metadata_and_xdg_desktop_entries() {
        let meta =
            r#"{"codexAppBrand":"chatgpt","codexBuildFlavor":"prod","version":"26.1027.30824"}"#;
        assert_eq!(
            parse_linux_package_version(meta).as_deref(),
            Some("26.1027.30824")
        );

        let desktop = r#"
[Desktop Entry]
Type=Application
Name=Claude
Exec=env ELECTRON_OZONE_PLATFORM_HINT=auto "/opt/Claude/claude-desktop" %u
MimeType=x-scheme-handler/claude;text/plain;

[Desktop Action new-window]
Name=New Window
Exec=/bin/false
"#;
        let parsed = parse_desktop_entry(desktop);
        assert_eq!(parsed.name.as_deref(), Some("Claude"));
        assert_eq!(parsed.entry_type.as_deref(), Some("Application"));
        assert!(!parsed.hidden);
        assert!(parsed
            .mime_types
            .iter()
            .any(|m| m == "x-scheme-handler/claude"));
        assert_eq!(
            extract_desktop_exec_program(parsed.exec.as_deref().unwrap()).as_deref(),
            Some("/opt/Claude/claude-desktop")
        );
    }

    #[test]
    fn detects_linux_codex_desktop_and_bundled_cli_under_chatgpt_resources() {
        let temp = tempfile::tempdir().unwrap();
        let codex_dir = temp.path().join("usr/lib/chatgpt");
        let chatgpt_bin = codex_dir.join("ChatGPT");
        let meta_path = codex_dir.join("resources/linux-package-metadata.json");
        let bundled_cli = codex_dir.join("resources/codex");

        write_executable(&chatgpt_bin);
        fs::create_dir_all(meta_path.parent().unwrap()).unwrap();
        fs::write(&meta_path, r#"{"version":"26.1027.30824"}"#).unwrap();
        write_executable(&bundled_cli);

        let linux_env = LinuxEnv {
            home: Some(temp.path().join("home")),
            xdg_data_home: Some(temp.path().join("home/.local/share")),
            xdg_data_dirs: vec![temp.path().join("usr/share")],
            xdg_config_home: Some(temp.path().join("home/.config")),
            system_codex_dir: codex_dir.clone(),
            claude_app_dirs: Vec::new(),
        };

        let app = detect_codex_desktop_linux(&linux_env, &[]).unwrap();
        assert_eq!(app.path, chatgpt_bin);
        assert_eq!(app.version.as_deref(), Some("26.1027.30824"));

        let (cli_path, _) = find_bundled_codex_cli_linux(Some(&app.path), &codex_dir).unwrap();
        assert_eq!(cli_path, bundled_cli);
    }

    #[test]
    fn detects_linux_codex_desktop_via_xdg_desktop_entry_fallback() {
        let temp = tempfile::tempdir().unwrap();
        let xdg_data_home = temp.path().join("home/.local/share");
        let codex_bin = temp.path().join("bin/codex-desktop");
        write_executable(&codex_bin);

        let desktop_file = xdg_data_home.join("applications/codex.desktop");
        fs::create_dir_all(desktop_file.parent().unwrap()).unwrap();
        fs::write(
            &desktop_file,
            format!(
                "[Desktop Entry]\nType=Application\nName=Codex\nExec={} %U\nMimeType=x-scheme-handler/codex;\n",
                codex_bin.display()
            ),
        )
        .unwrap();

        let linux_env = LinuxEnv {
            home: Some(temp.path().join("home")),
            xdg_data_home: Some(xdg_data_home),
            xdg_data_dirs: vec![temp.path().join("usr/share")],
            xdg_config_home: Some(temp.path().join("home/.config")),
            system_codex_dir: temp.path().join("nonexistent/chatgpt"),
            claude_app_dirs: Vec::new(),
        };

        let app = detect_codex_desktop_linux(&linux_env, &[]).unwrap();
        assert_eq!(app.path, codex_bin);
        assert_eq!(app.version, None);
    }

    #[test]
    fn detects_linux_claude_desktop_via_community_dir_xdg_desktop_and_config_fallback() {
        let temp = tempfile::tempdir().unwrap();
        let home = temp.path().join("home");
        let xdg_data_home = home.join(".local/share");
        let sys_share = temp.path().join("usr/share");
        let xdg_config_home = home.join(".config");
        let opt_claude = temp.path().join("opt/Claude");

        let linux_env = LinuxEnv {
            home: Some(home.clone()),
            xdg_data_home: Some(xdg_data_home.clone()),
            xdg_data_dirs: vec![sys_share.clone()],
            xdg_config_home: Some(xdg_config_home.clone()),
            system_codex_dir: temp.path().join("usr/lib/chatgpt"),
            claude_app_dirs: vec![opt_claude.clone()],
        };

        // 1. Config fallback when nothing else exists.
        let cfg = xdg_config_home.join("Claude/claude_desktop_config.json");
        fs::create_dir_all(cfg.parent().unwrap()).unwrap();
        fs::write(&cfg, "{}").unwrap();
        let from_cfg = detect_claude_desktop_linux(&linux_env, &[]).unwrap();
        assert_eq!(from_cfg.path, cfg);

        // 2. XDG .desktop entry in system dir with valid Exec binary overrides config fallback.
        let appimage = temp.path().join("apps/Claude.AppImage");
        write_executable(&appimage);
        let sys_desktop = sys_share.join("applications/claude-desktop.desktop");
        fs::create_dir_all(sys_desktop.parent().unwrap()).unwrap();
        fs::write(
            &sys_desktop,
            format!(
                "[Desktop Entry]\nType=Application\nName=Claude\nExec=\"{}\" %u\nMimeType=x-scheme-handler/claude;\n",
                appimage.display()
            ),
        )
        .unwrap();
        let from_xdg = detect_claude_desktop_linux(&linux_env, &[]).unwrap();
        assert_eq!(from_xdg.path, appimage);

        // 3. Higher-priority user entry with Hidden=true masks the system .desktop entry.
        let user_desktop = xdg_data_home.join("applications/claude-desktop.desktop");
        fs::create_dir_all(user_desktop.parent().unwrap()).unwrap();
        fs::write(
            &user_desktop,
            "[Desktop Entry]\nType=Application\nName=Claude\nHidden=true\n",
        )
        .unwrap();
        let masked = detect_claude_desktop_linux(&linux_env, &[]).unwrap();
        assert_eq!(masked.path, cfg);

        // 4. Community package dir `/opt/Claude` takes top priority and reads package version.
        let opt_exe = opt_claude.join("claude-desktop");
        write_executable(&opt_exe);
        fs::create_dir_all(opt_claude.join("resources/app")).unwrap();
        fs::write(
            opt_claude.join("resources/app/package.json"),
            r#"{"version":"0.8.4"}"#,
        )
        .unwrap();
        let from_opt = detect_claude_desktop_linux(&linux_env, &[]).unwrap();
        assert_eq!(from_opt.path, opt_exe);
        assert_eq!(from_opt.version.as_deref(), Some("0.8.4"));
    }

    #[test]
    fn resolves_xdg_claude_native_versions_dir() {
        let temp = tempfile::tempdir().unwrap();
        let linux_env = LinuxEnv {
            home: Some(temp.path().join("home")),
            xdg_data_home: Some(temp.path().join("custom-data")),
            ..Default::default()
        };
        assert_eq!(
            claude_native_versions_dir(&linux_env),
            Some(temp.path().join("custom-data/claude/versions"))
        );
    }
}
