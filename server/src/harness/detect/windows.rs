//! Windows-specific CLI PATH, MSIX/Store package, Uninstall registry, and desktop app detection.
//!
//! All path resolution, environment expansion, package name parsing, and desktop probing
//! functions are platform-independent so unit tests can exercise every branch on macOS/Linux.
use std::{
    env, fs,
    path::{Path, PathBuf},
};

use super::{collect_versioned_bins, read_codex_package_meta, DetectedApp};

const CODEX_STORE_PREFIXES: &[&str] = &["OpenAI.Codex"];
const CLAUDE_STORE_PREFIXES: &[&str] = &["Claude", "AnthropicPBC.Claude"];

#[derive(Debug, Default, Clone)]
pub(super) struct WindowsEnv {
    pub home: Option<PathBuf>,
    pub appdata: Option<PathBuf>,
    pub localappdata: Option<PathBuf>,
    pub program_files: Option<PathBuf>,
    pub nvm_symlink: Option<PathBuf>,
    pub fnm_dir: Option<PathBuf>,
}

impl WindowsEnv {
    pub(super) fn from_host() -> Self {
        let home = non_empty_env_path("USERPROFILE").or_else(dirs::home_dir);
        let appdata = non_empty_env_path("APPDATA")
            .or_else(|| home.as_ref().map(|h| h.join("AppData/Roaming")));
        let localappdata = non_empty_env_path("LOCALAPPDATA")
            .or_else(|| home.as_ref().map(|h| h.join("AppData/Local")));
        let program_files =
            non_empty_env_path("ProgramFiles").or_else(|| non_empty_env_path("PROGRAMFILES"));
        Self {
            home,
            appdata,
            localappdata,
            program_files,
            nvm_symlink: non_empty_env_path("NVM_SYMLINK"),
            fnm_dir: non_empty_env_path("FNM_DIR"),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct StorePackage {
    pub full_name: String,
    pub root_folder: Option<PathBuf>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(super) struct UninstallEntry {
    pub display_name: String,
    pub display_version: Option<String>,
    pub install_location: Option<String>,
    pub display_icon: Option<String>,
    pub uninstall_string: Option<String>,
}

fn non_empty_env_path(key: &str) -> Option<PathBuf> {
    let val = env::var_os(key)?;
    (!val.is_empty()).then(|| PathBuf::from(val))
}

/// Expand Windows `%VAR%` placeholders using a case-insensitive lookup.
/// Unresolved placeholders are left verbatim, matching `ExpandEnvironmentStringsW`.
#[cfg_attr(not(windows), allow(dead_code))]
pub(super) fn expand_windows_env_vars<F>(input: &str, lookup: F) -> String
where
    F: Fn(&str) -> Option<String>,
{
    let mut out = String::with_capacity(input.len());
    let mut rest = input;
    while let Some(start) = rest.find('%') {
        out.push_str(&rest[..start]);
        let after_start = &rest[start + 1..];
        let Some(end) = after_start.find('%') else {
            out.push('%');
            out.push_str(after_start);
            return out;
        };
        let var_name = &after_start[..end];
        if !var_name.is_empty() {
            if let Some(value) = lookup(var_name) {
                out.push_str(&value);
                rest = &after_start[end + 1..];
                continue;
            }
        }
        out.push('%');
        out.push_str(var_name);
        out.push('%');
        rest = &after_start[end + 1..];
    }
    out.push_str(rest);
    out
}

/// Expand `%VAR%` and split a Windows semicolon-separated `PATH` value into trimmed directory paths.
#[cfg_attr(not(windows), allow(dead_code))]
pub(super) fn split_windows_path<F>(raw: &str, lookup: F) -> Vec<PathBuf>
where
    F: Fn(&str) -> Option<String>,
{
    let expanded = expand_windows_env_vars(raw, lookup);
    let mut dirs = Vec::new();
    for segment in expanded.split(';') {
        let trimmed = segment.trim().trim_matches('"').trim();
        if !trimmed.is_empty() {
            dirs.push(PathBuf::from(trimmed));
        }
    }
    dirs
}

/// Collect Windows CLI search directories: latest registry `PATH` entries plus common
/// tool-manager and installer locations (npm, pnpm, Volta, fnm, Scoop, WinGet, Node.js, nvm-windows).
pub(super) fn collect_windows_cli_dirs(
    win_env: &WindowsEnv,
    registry_paths: &[PathBuf],
) -> Vec<PathBuf> {
    let mut dirs = Vec::new();
    let mut push_unique = |dir: PathBuf| {
        if !dir.as_os_str().is_empty() && !dirs.contains(&dir) {
            dirs.push(dir);
        }
    };

    for dir in registry_paths {
        push_unique(dir.clone());
    }

    if let Some(appdata) = &win_env.appdata {
        push_unique(appdata.join("npm"));
    }
    if let Some(local) = &win_env.localappdata {
        push_unique(local.join("pnpm"));
        push_unique(local.join("Volta/bin"));
        push_unique(local.join("Microsoft/WinGet/Links"));
        push_unique(local.join("Programs/claude"));
    }
    if let Some(home) = &win_env.home {
        push_unique(home.join("scoop/shims"));
    }
    if let Some(program_files) = &win_env.program_files {
        push_unique(program_files.join("nodejs"));
    }
    if let Some(nvm_symlink) = &win_env.nvm_symlink {
        push_unique(nvm_symlink.clone());
    }

    // fnm on Windows places `node.exe`, `npm.cmd`, and globally installed `.cmd` shims
    // directly under `node-versions/<ver>/installation`.
    let mut fnm_bins = Vec::new();
    if let Some(fnm_dir) = &win_env.fnm_dir {
        collect_versioned_bins(
            &fnm_dir.join("node-versions"),
            Some("installation"),
            &mut fnm_bins,
        );
    }
    if let Some(appdata) = &win_env.appdata {
        collect_versioned_bins(
            &appdata.join("fnm/node-versions"),
            Some("installation"),
            &mut fnm_bins,
        );
    }
    if let Some(local) = &win_env.localappdata {
        collect_versioned_bins(
            &local.join("fnm/node-versions"),
            Some("installation"),
            &mut fnm_bins,
        );
    }
    for dir in fnm_bins {
        push_unique(dir);
    }

    dirs
}

/// Parse a Microsoft Store / MSIX package full name:
/// `<Name>_<Version>_<Arch>_<ResourceId>_<PublisherId>`.
///
/// Only main packages (empty `ResourceId`, e.g. `OpenAI.Codex_26.1021.0.0_x64__2p2nqsd0c76g0`)
/// are accepted; split resource packages (`..._neutral_split.scale-125_...`) are ignored.
pub(super) fn parse_store_package_name<'a>(
    full_name: &'a str,
    prefixes: &[&str],
) -> Option<(&'a str, [u16; 4])> {
    let rest = prefixes.iter().find_map(|prefix| {
        let head = full_name.get(..prefix.len())?;
        if head.eq_ignore_ascii_case(prefix)
            && full_name.as_bytes().get(prefix.len()) == Some(&b'_')
        {
            Some(&full_name[prefix.len() + 1..])
        } else {
            None
        }
    })?;

    let fields: Vec<&str> = rest.split('_').collect();
    // Expect: [version, architecture, resource_id, publisher_id]
    if fields.len() != 4 || !fields[2].is_empty() || fields[3].is_empty() {
        return None;
    }

    let version_str = fields[0];
    let mut parts = version_str.split('.');
    let version = [
        parts.next()?.parse::<u16>().ok()?,
        parts.next()?.parse::<u16>().ok()?,
        parts.next()?.parse::<u16>().ok()?,
        parts.next()?.parse::<u16>().ok()?,
    ];
    if parts.next().is_some() {
        return None;
    }

    Some((version_str, version))
}

/// Select the highest-version main Store package matching any of `prefixes`.
pub(super) fn select_newest_store_package<'a>(
    packages: &'a [StorePackage],
    prefixes: &[&str],
) -> Option<(&'a StorePackage, String)> {
    let mut best: Option<(&'a StorePackage, &str, [u16; 4])> = None;
    for pkg in packages {
        let Some((ver_str, parsed)) = parse_store_package_name(&pkg.full_name, prefixes) else {
            continue;
        };
        let is_newer = match best {
            Some((_, _, best_ver)) => parsed > best_ver,
            None => true,
        };
        if is_newer {
            best = Some((pkg, ver_str, parsed));
        }
    }
    best.map(|(pkg, ver_str, _)| (pkg, ver_str.to_owned()))
}

/// Extract the parent directory of an executable path from a Windows registry value such as
/// `"D:\tools\Claude\Claude.exe,0"` or `"\"C:\Apps\Claude\Uninstall.exe\" /S"`.
pub(super) fn extract_exe_dir(raw: &str) -> Option<PathBuf> {
    let exe_path = extract_exe_path(raw)?;
    let idx = exe_path.rfind(['\\', '/'])?;
    (idx > 0).then(|| PathBuf::from(&exe_path[..idx]))
}

fn extract_exe_path(raw: &str) -> Option<String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return None;
    }
    let candidate = if let Some(after_quote) = trimmed.strip_prefix('"') {
        let end = after_quote.find('"')?;
        &after_quote[..end]
    } else {
        let lower = trimmed.to_ascii_lowercase();
        let idx = lower.rfind(".exe")?;
        &trimmed[..idx + 4]
    };
    candidate
        .to_ascii_lowercase()
        .ends_with(".exe")
        .then(|| candidate.to_owned())
}

pub(super) fn detect_codex_desktop_windows(
    win_env: &WindowsEnv,
    store_packages: &[StorePackage],
) -> Option<DetectedApp> {
    if let Some((pkg, version)) = select_newest_store_package(store_packages, CODEX_STORE_PREFIXES)
    {
        let path = pkg
            .root_folder
            .clone()
            .filter(|p| !p.as_os_str().is_empty())
            .unwrap_or_else(|| PathBuf::from(&pkg.full_name));
        return Some(DetectedApp {
            path,
            version: Some(version),
        });
    }

    if let Some(local) = &win_env.localappdata {
        for path in [
            local.join("Programs/Codex/Codex.exe"),
            local.join("Codex/Codex.exe"),
        ] {
            if path.is_file() {
                return Some(DetectedApp {
                    path,
                    version: None,
                });
            }
        }
    }

    None
}

/// Locate a bundled `codex.exe` inside a Windows Codex App root (either a Store package's
/// `PackageRootFolder` with `app/resources` or a classic install directory with `resources`).
pub(super) fn find_bundled_codex_cli_windows(
    desktop_path: &Path,
) -> Option<(PathBuf, Option<String>)> {
    let base = if desktop_path.is_file() {
        desktop_path.parent()?
    } else {
        desktop_path
    };

    for resources in [base.join("app/resources"), base.join("resources")] {
        let codex_cli_dir = resources.join("codex-cli");
        let pkg_json = codex_cli_dir.join("codex-package.json");
        if pkg_json.is_file() {
            let (entrypoint, version) = read_codex_package_meta(&pkg_json);
            if let Some(entry) = entrypoint {
                let candidate = codex_cli_dir.join(&entry);
                if candidate.is_file() {
                    return Some((candidate, version));
                }
                let exe_candidate = codex_cli_dir.join(format!("{entry}.exe"));
                if exe_candidate.is_file() {
                    return Some((exe_candidate, version));
                }
            }
            for rel in ["bin/codex.exe", "codex.exe"] {
                let candidate = codex_cli_dir.join(rel);
                if candidate.is_file() {
                    return Some((candidate, version));
                }
            }
        }
        for candidate in [
            resources.join("codex.exe"),
            resources.join("bin/codex.exe"),
            codex_cli_dir.join("bin/codex.exe"),
        ] {
            if candidate.is_file() {
                return Some((candidate, None));
            }
        }
    }

    None
}

fn is_claude_desktop_display_name(name: &str) -> bool {
    let trimmed = name.trim();
    trimmed.eq_ignore_ascii_case("Claude")
        || trimmed.eq_ignore_ascii_case("Claude Desktop")
        || trimmed.eq_ignore_ascii_case("Anthropic Claude")
}

fn find_claude_uninstall_entry(entries: &[UninstallEntry]) -> Option<&UninstallEntry> {
    entries
        .iter()
        .find(|entry| is_claude_desktop_display_name(&entry.display_name))
}

fn non_empty_trimmed(opt: Option<&str>) -> Option<String> {
    let trimmed = opt?.trim();
    (!trimmed.is_empty()).then(|| trimmed.to_owned())
}

fn resolve_uninstall_claude_exe(entry: &UninstallEntry) -> Option<PathBuf> {
    if let Some(icon) = entry.display_icon.as_deref() {
        if let Some(exe) = extract_exe_path(icon) {
            let path = PathBuf::from(&exe);
            if path.is_file() {
                return Some(path);
            }
        }
    }

    let mut candidate_dirs = Vec::new();
    if let Some(loc) = entry.install_location.as_deref() {
        let trimmed = loc.trim().trim_matches('"').trim();
        if !trimmed.is_empty() {
            candidate_dirs.push(PathBuf::from(trimmed));
        }
    }
    if let Some(icon) = entry.display_icon.as_deref() {
        if let Some(dir) = extract_exe_dir(icon) {
            candidate_dirs.push(dir);
        }
    }
    if let Some(uninstall) = entry.uninstall_string.as_deref() {
        if let Some(dir) = extract_exe_dir(uninstall) {
            candidate_dirs.push(dir);
        }
    }

    for dir in candidate_dirs {
        for exe in ["claude.exe", "Claude.exe"] {
            let path = dir.join(exe);
            if path.is_file() {
                return Some(path);
            }
        }
    }

    None
}

fn find_claude_msix_config(localappdata: &Path) -> Option<PathBuf> {
    let packages_dir = localappdata.join("Packages");
    let Ok(entries) = fs::read_dir(&packages_dir) else {
        return None;
    };
    let mut matched_dirs: Vec<PathBuf> = entries
        .flatten()
        .map(|entry| entry.path())
        .filter(|path| {
            path.is_dir()
                && path
                    .file_name()
                    .and_then(|name| name.to_str())
                    .is_some_and(|name| {
                        name.starts_with("Claude_") || name.starts_with("AnthropicPBC.Claude_")
                    })
        })
        .collect();
    matched_dirs.sort();
    for dir in matched_dirs {
        let cfg = dir.join("LocalCache/Roaming/Claude/claude_desktop_config.json");
        if cfg.is_file() {
            return Some(cfg);
        }
    }
    None
}

pub(super) fn detect_claude_desktop_windows(
    win_env: &WindowsEnv,
    store_packages: &[StorePackage],
    uninstall_entries: &[UninstallEntry],
) -> Option<DetectedApp> {
    if let Some((pkg, version)) = select_newest_store_package(store_packages, CLAUDE_STORE_PREFIXES)
    {
        let path = pkg
            .root_folder
            .clone()
            .filter(|p| !p.as_os_str().is_empty())
            .unwrap_or_else(|| PathBuf::from(&pkg.full_name));
        return Some(DetectedApp {
            path,
            version: Some(version),
        });
    }

    let uninstall_match = find_claude_uninstall_entry(uninstall_entries);
    let uninstall_version =
        uninstall_match.and_then(|entry| non_empty_trimmed(entry.display_version.as_deref()));

    if let Some(local) = &win_env.localappdata {
        for path in [
            local.join("AnthropicClaude/claude.exe"),
            local.join("Programs/Claude/Claude.exe"),
        ] {
            if path.is_file() {
                return Some(DetectedApp {
                    path,
                    version: uninstall_version,
                });
            }
        }
    }

    if let Some(entry) = uninstall_match {
        if let Some(path) = resolve_uninstall_claude_exe(entry) {
            return Some(DetectedApp {
                path,
                version: uninstall_version,
            });
        }
    }

    if let Some(local) = &win_env.localappdata {
        if let Some(msix_cfg) = find_claude_msix_config(local) {
            return Some(DetectedApp {
                path: msix_cfg,
                version: uninstall_version,
            });
        }
    }

    if let Some(appdata) = &win_env.appdata {
        let desktop_cfg = appdata.join("Claude/claude_desktop_config.json");
        if desktop_cfg.is_file() {
            return Some(DetectedApp {
                path: desktop_cfg,
                version: uninstall_version,
            });
        }
    }

    if let Some(local) = &win_env.localappdata {
        let desktop_cfg = local.join("Claude/claude_desktop_config.json");
        if desktop_cfg.is_file() {
            return Some(DetectedApp {
                path: desktop_cfg,
                version: uninstall_version,
            });
        }
    }

    None
}

// ---------------------------------------------------------------------------
// Host entrypoints & thin Windows Registry adapters
// ---------------------------------------------------------------------------

pub(super) fn host_cli_search_dirs() -> Vec<PathBuf> {
    let win_env = WindowsEnv::from_host();
    let registry_paths = read_registry_path_dirs();
    collect_windows_cli_dirs(&win_env, &registry_paths)
}

pub(super) fn detect_host_codex_desktop() -> Option<DetectedApp> {
    let win_env = WindowsEnv::from_host();
    let store_packages = read_store_packages(CODEX_STORE_PREFIXES);
    detect_codex_desktop_windows(&win_env, &store_packages)
}

pub(super) fn detect_host_claude_desktop() -> Option<DetectedApp> {
    let win_env = WindowsEnv::from_host();
    let store_packages = read_store_packages(CLAUDE_STORE_PREFIXES);
    let uninstall_entries = read_uninstall_entries();
    detect_claude_desktop_windows(&win_env, &store_packages, &uninstall_entries)
}

#[cfg(windows)]
fn read_registry_path_dirs() -> Vec<PathBuf> {
    use winreg::{
        enums::{HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE, KEY_READ},
        RegKey,
    };

    let lookup_env = |name: &str| -> Option<String> {
        if let Some((_, val)) = env::vars().find(|(k, _)| k.eq_ignore_ascii_case(name)) {
            return Some(val);
        }
        for (hive, subkey) in [
            (HKEY_CURRENT_USER, r"Environment"),
            (
                HKEY_LOCAL_MACHINE,
                r"SYSTEM\CurrentControlSet\Control\Session Manager\Environment",
            ),
        ] {
            if let Ok(key) = RegKey::predef(hive).open_subkey_with_flags(subkey, KEY_READ) {
                if let Ok(val) = key.get_value::<String, _>(name) {
                    if !val.is_empty() {
                        return Some(val);
                    }
                }
            }
        }
        None
    };

    let mut dirs = Vec::new();
    let sources = [
        (
            HKEY_LOCAL_MACHINE,
            r"SYSTEM\CurrentControlSet\Control\Session Manager\Environment",
        ),
        (HKEY_CURRENT_USER, r"Environment"),
    ];
    for (hive, subkey) in sources {
        let Ok(key) = RegKey::predef(hive).open_subkey_with_flags(subkey, KEY_READ) else {
            continue;
        };
        let Ok(raw_path) = key.get_value::<String, _>("Path") else {
            continue;
        };
        for dir in split_windows_path(&raw_path, lookup_env) {
            if !dirs.contains(&dir) {
                dirs.push(dir);
            }
        }
    }
    dirs
}

#[cfg(not(windows))]
fn read_registry_path_dirs() -> Vec<PathBuf> {
    Vec::new()
}

#[cfg(windows)]
fn read_store_packages(prefixes: &[&str]) -> Vec<StorePackage> {
    use winreg::{
        enums::{HKEY_CURRENT_USER, KEY_READ},
        RegKey,
    };

    const APPX_PACKAGES_KEY: &str = r"Software\Classes\Local Settings\Software\Microsoft\Windows\CurrentVersion\AppModel\Repository\Packages";
    let Ok(packages_key) =
        RegKey::predef(HKEY_CURRENT_USER).open_subkey_with_flags(APPX_PACKAGES_KEY, KEY_READ)
    else {
        return Vec::new();
    };

    let mut results = Vec::new();
    for full_name in packages_key.enum_keys().flatten() {
        let matches_prefix = prefixes.iter().any(|prefix| {
            full_name
                .get(..prefix.len())
                .is_some_and(|head| head.eq_ignore_ascii_case(prefix))
                && full_name.as_bytes().get(prefix.len()) == Some(&b'_')
        });
        if !matches_prefix {
            continue;
        }
        let root_folder = packages_key
            .open_subkey_with_flags(&full_name, KEY_READ)
            .ok()
            .and_then(|sub| sub.get_value::<String, _>("PackageRootFolder").ok())
            .map(|s| s.trim().to_owned())
            .filter(|s| !s.is_empty())
            .map(PathBuf::from);
        results.push(StorePackage {
            full_name,
            root_folder,
        });
    }
    results
}

#[cfg(not(windows))]
fn read_store_packages(_prefixes: &[&str]) -> Vec<StorePackage> {
    Vec::new()
}

#[cfg(windows)]
fn read_uninstall_entries() -> Vec<UninstallEntry> {
    use winreg::{
        enums::{
            HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE, KEY_READ, KEY_WOW64_32KEY, KEY_WOW64_64KEY,
        },
        RegKey,
    };

    let mut entries = Vec::new();
    let hives = [HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE];
    let roots = [
        (
            r"Software\Microsoft\Windows\CurrentVersion\Uninstall",
            KEY_READ | KEY_WOW64_64KEY,
        ),
        (
            r"Software\WOW6432Node\Microsoft\Windows\CurrentVersion\Uninstall",
            KEY_READ | KEY_WOW64_32KEY,
        ),
    ];

    for hive in hives {
        for (root, flags) in roots {
            let Ok(root_key) = RegKey::predef(hive).open_subkey_with_flags(root, flags) else {
                continue;
            };
            for subkey_name in root_key.enum_keys().flatten() {
                let Ok(item) = root_key.open_subkey_with_flags(&subkey_name, flags) else {
                    continue;
                };
                let Ok(display_name) = item.get_value::<String, _>("DisplayName") else {
                    continue;
                };
                if display_name.trim().is_empty() {
                    continue;
                }
                entries.push(UninstallEntry {
                    display_name,
                    display_version: item.get_value::<String, _>("DisplayVersion").ok(),
                    install_location: item.get_value::<String, _>("InstallLocation").ok(),
                    display_icon: item.get_value::<String, _>("DisplayIcon").ok(),
                    uninstall_string: item.get_value::<String, _>("UninstallString").ok(),
                });
            }
        }
    }
    entries
}

#[cfg(not(windows))]
fn read_uninstall_entries() -> Vec<UninstallEntry> {
    Vec::new()
}

#[cfg(test)]
mod tests {
    use std::collections::HashMap;

    use super::*;

    #[test]
    fn expands_windows_env_vars_and_splits_path() {
        let mut vars = HashMap::new();
        vars.insert("USERPROFILE", r"C:\Users\alice");
        vars.insert("LOCALAPPDATA", r"C:\Users\alice\AppData\Local");
        vars.insert("SYSTEMROOT", r"C:\Windows");
        let lookup = |k: &str| {
            vars.iter()
                .find(|(key, _)| key.eq_ignore_ascii_case(k))
                .map(|(_, v)| (*v).to_owned())
        };

        let raw = r#"%SystemRoot%\system32; "%USERPROFILE%\.local\bin" ; %LOCALAPPDATA%\Volta\bin; ; %UNKNOWN%\bin"#;
        let dirs = split_windows_path(raw, lookup);
        assert_eq!(
            dirs,
            vec![
                PathBuf::from(r"C:\Windows\system32"),
                PathBuf::from(r"C:\Users\alice\.local\bin"),
                PathBuf::from(r"C:\Users\alice\AppData\Local\Volta\bin"),
                PathBuf::from(r"%UNKNOWN%\bin"),
            ]
        );
    }

    #[test]
    fn collects_windows_cli_dirs_including_registry_volta_fnm_scoop_winget_nodejs() {
        let temp = tempfile::tempdir().unwrap();
        let home = temp.path().join("home");
        let appdata = home.join("AppData/Roaming");
        let local = home.join("AppData/Local");
        let prog_files = temp.path().join("ProgramFiles");

        // Stage two fnm versions to verify newest-first scanning.
        let fnm_old = appdata.join("fnm/node-versions/v20.11.0/installation");
        let fnm_new = appdata.join("fnm/node-versions/v22.14.0/installation");
        fs::create_dir_all(&fnm_old).unwrap();
        fs::create_dir_all(&fnm_new).unwrap();

        let win_env = WindowsEnv {
            home: Some(home.clone()),
            appdata: Some(appdata.clone()),
            localappdata: Some(local.clone()),
            program_files: Some(prog_files.clone()),
            nvm_symlink: Some(temp.path().join("nvm-current")),
            fnm_dir: None,
        };
        let reg_dir = temp.path().join("custom-reg-bin");
        let dirs = collect_windows_cli_dirs(&win_env, std::slice::from_ref(&reg_dir));

        assert_eq!(dirs[0], reg_dir);
        assert!(dirs.contains(&appdata.join("npm")));
        assert!(dirs.contains(&local.join("Volta/bin")));
        assert!(dirs.contains(&local.join("Microsoft/WinGet/Links")));
        assert!(dirs.contains(&home.join("scoop/shims")));
        assert!(dirs.contains(&prog_files.join("nodejs")));
        let idx_new = dirs.iter().position(|d| d == &fnm_new).unwrap();
        let idx_old = dirs.iter().position(|d| d == &fnm_old).unwrap();
        assert!(idx_new < idx_old);
    }

    #[test]
    fn parses_store_packages_and_ignores_split_resource_packages() {
        let packages = vec![
            StorePackage {
                full_name: "OpenAI.Codex_26.1021.0.0_x64__2p2nqsd0c76g0".into(),
                root_folder: Some(PathBuf::from(
                    r"C:\Program Files\WindowsApps\OpenAI.Codex_26.1021.0.0_x64__2p2nqsd0c76g0",
                )),
            },
            StorePackage {
                full_name: "OpenAI.Codex_26.1209.0.0_neutral_split.scale-125_2p2nqsd0c76g0".into(),
                root_folder: None,
            },
            StorePackage {
                full_name: "OpenAI.Codex_26.1105.2.0_x64__2p2nqsd0c76g0".into(),
                root_folder: Some(PathBuf::from(
                    r"C:\Program Files\WindowsApps\OpenAI.Codex_26.1105.2.0_x64__2p2nqsd0c76g0",
                )),
            },
        ];

        let (selected, ver) = select_newest_store_package(&packages, CODEX_STORE_PREFIXES).unwrap();
        assert_eq!(ver, "26.1105.2.0");
        assert_eq!(
            selected.full_name,
            "OpenAI.Codex_26.1105.2.0_x64__2p2nqsd0c76g0"
        );
    }

    #[test]
    fn detects_codex_desktop_windows_store_and_bundled_cli_then_fallback_exe() {
        let temp = tempfile::tempdir().unwrap();
        let store_root = temp
            .path()
            .join("OpenAI.Codex_26.1105.2.0_x64__2p2nqsd0c76g0");
        let bundled_cli = store_root.join("app/resources/codex.exe");
        fs::create_dir_all(bundled_cli.parent().unwrap()).unwrap();
        fs::write(&bundled_cli, b"stub").unwrap();

        let win_env = WindowsEnv {
            localappdata: Some(temp.path().join("Local")),
            ..Default::default()
        };
        let store_packages = vec![StorePackage {
            full_name: "OpenAI.Codex_26.1105.2.0_x64__2p2nqsd0c76g0".into(),
            root_folder: Some(store_root.clone()),
        }];

        let app = detect_codex_desktop_windows(&win_env, &store_packages).unwrap();
        assert_eq!(app.path, store_root);
        assert_eq!(app.version.as_deref(), Some("26.1105.2.0"));

        let (cli_path, _) = find_bundled_codex_cli_windows(&app.path).unwrap();
        assert_eq!(cli_path, bundled_cli);

        // Fallback to classic `%LOCALAPPDATA%\Programs\Codex\Codex.exe` when no Store pkg exists.
        let classic_exe = temp.path().join("Local/Programs/Codex/Codex.exe");
        fs::create_dir_all(classic_exe.parent().unwrap()).unwrap();
        fs::write(&classic_exe, b"stub").unwrap();

        let fallback = detect_codex_desktop_windows(&win_env, &[]).unwrap();
        assert_eq!(fallback.path, classic_exe);
        assert_eq!(fallback.version, None);
    }

    #[test]
    fn detects_claude_desktop_windows_across_store_classic_uninstall_and_msix_config() {
        let temp = tempfile::tempdir().unwrap();
        let local = temp.path().join("Local");
        let roaming = temp.path().join("Roaming");
        let win_env = WindowsEnv {
            localappdata: Some(local.clone()),
            appdata: Some(roaming.clone()),
            ..Default::default()
        };

        // 1. Store / MSIX package in registry takes priority.
        let store_pkgs = vec![StorePackage {
            full_name: "AnthropicPBC.Claude_1.2.3.0_x64__fnn82j28hfe8t".into(),
            root_folder: Some(temp.path().join("ClaudeStore")),
        }];
        let store_app = detect_claude_desktop_windows(&win_env, &store_pkgs, &[]).unwrap();
        assert_eq!(store_app.version.as_deref(), Some("1.2.3.0"));
        assert_eq!(store_app.path, temp.path().join("ClaudeStore"));

        // 2. MSIX LocalCache config fallback when registry is empty and exe not in classic paths.
        let msix_cfg = local.join(
            "Packages/Claude_pzs8sxrjxfjjc/LocalCache/Roaming/Claude/claude_desktop_config.json",
        );
        fs::create_dir_all(msix_cfg.parent().unwrap()).unwrap();
        fs::write(&msix_cfg, "{}").unwrap();
        let from_msix_cfg = detect_claude_desktop_windows(&win_env, &[], &[]).unwrap();
        assert_eq!(from_msix_cfg.path, msix_cfg);

        // 3. Uninstall registry custom install path + DisplayVersion beats config fallback.
        let custom_dir = temp.path().join("CustomClaude");
        let custom_exe = custom_dir.join("Claude.exe");
        fs::create_dir_all(&custom_dir).unwrap();
        fs::write(&custom_exe, b"stub").unwrap();
        let uninstall = vec![
            UninstallEntry {
                display_name: "Claude Code".into(),
                display_version: Some("9.9.9".into()),
                ..Default::default()
            },
            UninstallEntry {
                display_name: "Claude".into(),
                display_version: Some("0.9.12".into()),
                install_location: Some(custom_dir.display().to_string()),
                display_icon: Some(format!("{},0", custom_exe.display())),
                uninstall_string: None,
            },
        ];
        let from_uninstall = detect_claude_desktop_windows(&win_env, &[], &uninstall).unwrap();
        assert_eq!(from_uninstall.path, custom_exe);
        assert_eq!(from_uninstall.version.as_deref(), Some("0.9.12"));

        // 4. Classic AnthropicClaude\claude.exe gets DisplayVersion enriched from Uninstall entry.
        let classic_exe = local.join("AnthropicClaude/claude.exe");
        fs::create_dir_all(classic_exe.parent().unwrap()).unwrap();
        fs::write(&classic_exe, b"stub").unwrap();
        let from_classic = detect_claude_desktop_windows(&win_env, &[], &uninstall).unwrap();
        assert_eq!(from_classic.path, classic_exe);
        assert_eq!(from_classic.version.as_deref(), Some("0.9.12"));
    }

    #[test]
    fn detects_claude_desktop_windows_store_localcache_and_roaming_local_configs() {
        let temp = tempfile::tempdir().unwrap();
        let local = temp.path().join("Local");
        let roaming = temp.path().join("Roaming");
        let win_env = WindowsEnv {
            localappdata: Some(local.clone()),
            appdata: Some(roaming.clone()),
            ..Default::default()
        };

        // 1. `%LOCALAPPDATA%\Claude\claude_desktop_config.json` fallback.
        let local_cfg = local.join("Claude/claude_desktop_config.json");
        fs::create_dir_all(local_cfg.parent().unwrap()).unwrap();
        fs::write(&local_cfg, "{}").unwrap();
        assert_eq!(
            detect_claude_desktop_windows(&win_env, &[], &[])
                .unwrap()
                .path,
            local_cfg
        );

        // 2. `%APPDATA%\Claude\claude_desktop_config.json` takes precedence over Local config.
        let roaming_cfg = roaming.join("Claude/claude_desktop_config.json");
        fs::create_dir_all(roaming_cfg.parent().unwrap()).unwrap();
        fs::write(&roaming_cfg, "{}").unwrap();
        assert_eq!(
            detect_claude_desktop_windows(&win_env, &[], &[])
                .unwrap()
                .path,
            roaming_cfg
        );

        // 3. Store `AnthropicPBC.Claude_*` LocalCache config takes precedence over classic configs.
        let store_cfg = local.join(
            "Packages/AnthropicPBC.Claude_fnn82j28hfe8t/LocalCache/Roaming/Claude/claude_desktop_config.json",
        );
        fs::create_dir_all(store_cfg.parent().unwrap()).unwrap();
        fs::write(&store_cfg, "{}").unwrap();
        assert_eq!(
            detect_claude_desktop_windows(&win_env, &[], &[])
                .unwrap()
                .path,
            store_cfg
        );
    }

    #[test]
    fn extracts_exe_dir_from_icon_and_uninstall_strings() {
        assert_eq!(
            extract_exe_dir(r"D:\tools\Claude\Claude.exe,0"),
            Some(PathBuf::from(r"D:\tools\Claude"))
        );
        assert_eq!(
            extract_exe_dir(r#""C:\Program Files\Claude\Uninstall Claude.exe" /currentuser"#),
            Some(PathBuf::from(r"C:\Program Files\Claude"))
        );
        assert_eq!(extract_exe_dir("not-an-exe"), None);
    }
}
