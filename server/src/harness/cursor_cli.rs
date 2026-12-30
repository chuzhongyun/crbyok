//! Non-invasive, reversible shell wrapper management for Cursor CLI (`cursor-agent`).
//!
//! Instead of modifying the `cursor-agent` binary or polluting the user's global
//! shell with `HTTPS_PROXY`, CR BYOK installs a small marked shell function that
//! loads `<data_dir>/cursor-agent-proxy.env` inside a subshell only while
//! `cursor-agent` executes. Updating or removing the env file tracks Cursor's
//! dynamic local proxy port without requiring the user to re-source their rc file.

use std::{
    env, fs,
    path::{Path, PathBuf},
};

use control_api::HarnessConfigState;
use parking_lot::Mutex;

use crate::{config, Error, Result};

use super::journal::{atomic_write_text, read_optional_text, remove_if_exists};

const START_MARKER: &str = "# >>> CR BYOK cursor-agent >>>";
const END_MARKER: &str = "# <<< CR BYOK cursor-agent <<<";
const ENV_FILE_NAME: &str = "cursor-agent-proxy.env";
const MANAGED_RC_RECORD_FILE: &str = "cursor-agent-rc-paths.json";

static CURSOR_CLI_LOCK: Mutex<()> = Mutex::new(());

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum ShellKind {
    Posix,
    Fish,
    PowerShell,
}

#[derive(Clone, Debug)]
pub(crate) struct CursorCliBinary {
    pub(crate) installed: bool,
    pub(crate) path: Option<String>,
}

#[derive(Clone, Debug)]
pub(crate) struct CursorCliInspection {
    pub(crate) state: HarnessConfigState,
    pub(crate) profile_paths: Vec<String>,
    pub(crate) env_file_path: String,
}

pub(crate) fn env_file_path() -> Result<PathBuf> {
    Ok(config::managed_data_dir()?.join(ENV_FILE_NAME))
}

fn managed_rc_record_path() -> Result<PathBuf> {
    Ok(config::managed_data_dir()?.join(MANAGED_RC_RECORD_FILE))
}

pub(crate) fn detect_binary() -> CursorCliBinary {
    let candidates = candidate_binary_paths();
    for path in candidates {
        if path.is_file() {
            return CursorCliBinary {
                installed: true,
                path: Some(path.display().to_string()),
            };
        }
    }
    if let Some(found) = find_in_path(if cfg!(windows) {
        &["cursor-agent.exe", "cursor-agent.cmd", "cursor-agent"][..]
    } else {
        &["cursor-agent"][..]
    }) {
        return CursorCliBinary {
            installed: true,
            path: Some(found.display().to_string()),
        };
    }
    CursorCliBinary {
        installed: false,
        path: None,
    }
}

fn candidate_binary_paths() -> Vec<PathBuf> {
    let mut paths = Vec::new();
    if let Some(home) = dirs::home_dir() {
        if cfg!(windows) {
            if let Some(local) = env::var_os("LOCALAPPDATA") {
                paths.push(PathBuf::from(&local).join("cursor-agent/cursor-agent.exe"));
                paths.push(PathBuf::from(&local).join("Programs/cursor-agent/cursor-agent.exe"));
            }
            paths.push(home.join(".local/bin/cursor-agent.exe"));
        } else {
            paths.push(home.join(".local/bin/cursor-agent"));
            paths.push(PathBuf::from("/opt/homebrew/bin/cursor-agent"));
            paths.push(PathBuf::from("/usr/local/bin/cursor-agent"));
        }
    }
    paths
}

fn find_in_path(names: &[&str]) -> Option<PathBuf> {
    let path_var = env::var_os("PATH")?;
    for dir in env::split_paths(&path_var) {
        for name in names {
            let candidate = dir.join(name);
            if candidate.is_file() {
                return Some(candidate);
            }
        }
    }
    None
}

fn target_shell_profiles() -> Result<Vec<(PathBuf, ShellKind)>> {
    let home = dirs::home_dir()
        .ok_or_else(|| Error::Config("cannot resolve user home directory".into()))?;
    let mut targets = Vec::new();
    if cfg!(windows) {
        let docs = home.join("Documents");
        let ps7 = docs.join("PowerShell/Microsoft.PowerShell_profile.ps1");
        let ps5 = docs.join("WindowsPowerShell/Microsoft.PowerShell_profile.ps1");
        if ps7.is_file() {
            targets.push((ps7, ShellKind::PowerShell));
        }
        if ps5.is_file() {
            targets.push((ps5, ShellKind::PowerShell));
        }
        if targets.is_empty() {
            targets.push((
                docs.join("PowerShell/Microsoft.PowerShell_profile.ps1"),
                ShellKind::PowerShell,
            ));
        }
        return Ok(targets);
    }

    let zshrc = home.join(".zshrc");
    let bashrc = home.join(".bashrc");
    let bash_profile = home.join(".bash_profile");
    let fish = home.join(".config/fish/config.fish");

    if zshrc.is_file() {
        targets.push((zshrc.clone(), ShellKind::Posix));
    }
    if bashrc.is_file() {
        targets.push((bashrc.clone(), ShellKind::Posix));
    } else if cfg!(target_os = "macos") && bash_profile.is_file() {
        targets.push((bash_profile.clone(), ShellKind::Posix));
    }
    if fish.is_file() {
        targets.push((fish.clone(), ShellKind::Fish));
    }
    if targets.is_empty() {
        let shell = env::var("SHELL").unwrap_or_default();
        if shell.ends_with("fish") {
            targets.push((fish, ShellKind::Fish));
        } else if shell.ends_with("bash") {
            targets.push((bashrc, ShellKind::Posix));
        } else {
            targets.push((zshrc, ShellKind::Posix));
        }
    }
    Ok(targets)
}

fn posix_quote(value: &str) -> String {
    format!("'{}'", value.replace('\'', "'\"'\"'"))
}

fn ps_quote(value: &str) -> String {
    format!("'{}'", value.replace('\'', "''"))
}

fn render_env_file(proxy_url: &str, ca_path: &Path) -> String {
    let ca = ca_path.to_string_lossy();
    format!(
        "# Managed by CR BYOK for cursor-agent. Do not edit manually.\n\
HTTP_PROXY={proxy}\n\
HTTPS_PROXY={proxy}\n\
http_proxy={proxy}\n\
https_proxy={proxy}\n\
NODE_USE_ENV_PROXY='1'\n\
NODE_EXTRA_CA_CERTS={ca}\n\
NO_PROXY='127.0.0.1,localhost,::1'\n\
no_proxy='127.0.0.1,localhost,::1'\n",
        proxy = posix_quote(proxy_url),
        ca = posix_quote(&ca),
    )
}

fn render_wrapper_block(shell: ShellKind, env_file: &Path) -> String {
    let env_str = env_file.to_string_lossy();
    match shell {
        ShellKind::Posix => format!(
            "{START_MARKER}\n\
cursor-agent() {{\n\
  if [ -f {env} ]; then\n\
    (set -a; . {env}; set +a; command cursor-agent \"$@\")\n\
  else\n\
    command cursor-agent \"$@\"\n\
  fi\n\
}}\n\
{END_MARKER}",
            env = posix_quote(&env_str)
        ),
        ShellKind::Fish => format!(
            "{START_MARKER}\n\
function cursor-agent --wraps cursor-agent\n\
  if test -f {env}\n\
    set -l _env_args\n\
    for _line in (string match -r '^[^#].*=.*' < {env})\n\
      set -l _pair (string replace -r '^([^=]+)=\\x27(.*)\\x27$' '$1=$2' -- $_line)\n\
      set -a _env_args $_pair\n\
    end\n\
    env $_env_args command cursor-agent $argv\n\
  else\n\
    command cursor-agent $argv\n\
  end\n\
end\n\
{END_MARKER}",
            env = posix_quote(&env_str)
        ),
        ShellKind::PowerShell => format!(
            "{START_MARKER}\n\
function cursor-agent {{\n\
  $envFile = {env}\n\
  $prev = @{{}}\n\
  if (Test-Path $envFile) {{\n\
    Get-Content $envFile | ForEach-Object {{\n\
      if ($_ -match '^([A-Za-z0-9_]+)=\\x27?(.*)\\x27?$') {{\n\
        $k = $Matches[1]; $v = $Matches[2].Trim(\"'\")\n\
        $prev[$k] = [Environment]::GetEnvironmentVariable($k, 'Process')\n\
        [Environment]::SetEnvironmentVariable($k, $v, 'Process')\n\
      }}\n\
    }}\n\
  }}\n\
  try {{\n\
    $bin = Get-Command cursor-agent -CommandType Application -ErrorAction Stop | Select-Object -First 1\n\
    & $bin.Source @args\n\
  }} finally {{\n\
    foreach ($k in $prev.Keys) {{ [Environment]::SetEnvironmentVariable($k, $prev[$k], 'Process') }}\n\
  }}\n\
}}\n\
{END_MARKER}",
            env = ps_quote(&env_str)
        ),
    }
}

fn upsert_marked_block(existing: Option<&str>, block: &str) -> String {
    let base = existing.unwrap_or("");
    let cleaned = strip_marked_block(base);
    if cleaned.trim().is_empty() {
        format!("{block}\n")
    } else {
        let trimmed_end = cleaned.trim_end_matches('\n');
        format!("{trimmed_end}\n\n{block}\n")
    }
}

fn strip_marked_block(source: &str) -> String {
    let mut current = source.to_owned();
    while let Some(start) = current.find(START_MARKER) {
        let search_from = start + START_MARKER.len();
        let Some(end_rel) = current[search_from..].find(END_MARKER) else {
            break;
        };
        let mut end = search_from + end_rel + END_MARKER.len();
        if current[end..].starts_with("\r\n") {
            end += 2;
        } else if current[end..].starts_with('\n') {
            end += 1;
        }
        let mut remove_start = start;
        while remove_start > 0 && current.as_bytes()[remove_start - 1] == b'\n' {
            if remove_start >= 2 && current.as_bytes()[remove_start - 2] == b'\n' {
                remove_start -= 1;
            } else {
                break;
            }
        }
        current.replace_range(remove_start..end, "");
    }
    current
}

fn has_marked_block(source: &str) -> bool {
    source.contains(START_MARKER) && source.contains(END_MARKER)
}

fn read_recorded_rc_paths() -> Vec<PathBuf> {
    let Ok(record_path) = managed_rc_record_path() else {
        return Vec::new();
    };
    let Ok(Some(raw)) = read_optional_text(&record_path) else {
        return Vec::new();
    };
    serde_json::from_str::<Vec<String>>(&raw)
        .unwrap_or_default()
        .into_iter()
        .map(PathBuf::from)
        .collect()
}

fn write_recorded_rc_paths(paths: &[PathBuf]) {
    if let Ok(record_path) = managed_rc_record_path() {
        let serialized: Vec<String> = paths.iter().map(|p| p.display().to_string()).collect();
        if let Ok(json) = serde_json::to_string_pretty(&serialized) {
            let _ = atomic_write_text(&record_path, &json);
        }
    }
}

/// Syncs only `<data_dir>/cursor-agent-proxy.env` when the Cursor MITM proxy
/// starts, rotates ports, or stops. Safe to call even if `cursor-agent`
/// takeover is disabled (only writes when the wrapper is active or enabled).
pub(crate) fn sync_proxy_env(enabled: bool, proxy_url: Option<&str>, ca_path: &Path) -> Result<()> {
    let _guard = CURSOR_CLI_LOCK.lock();
    let env_path = env_file_path()?;
    if enabled {
        if let Some(url) = proxy_url.filter(|u| !u.trim().is_empty()) {
            let content = render_env_file(url, ca_path);
            atomic_write_text(&env_path, &content)?;
            return Ok(());
        }
    }
    remove_if_exists(&env_path)
}

/// Best-effort hook called by the local Cursor proxy actor on start/stop:
/// updates the env file if `cursor-agent` shell wrapper is currently installed.
pub(crate) fn sync_proxy_env_if_managed(proxy_url: Option<&str>, ca_path: &Path) {
    let _guard = CURSOR_CLI_LOCK.lock();
    let Ok(env_path) = env_file_path() else {
        return;
    };
    let managed = !read_recorded_rc_paths().is_empty();
    if !managed {
        let _ = remove_if_exists(&env_path);
        return;
    }
    if let Some(url) = proxy_url.filter(|u| !u.trim().is_empty()) {
        let content = render_env_file(url, ca_path);
        let _ = atomic_write_text(&env_path, &content);
    } else {
        let _ = remove_if_exists(&env_path);
    }
}

pub(crate) fn apply(proxy_url: Option<&str>, ca_path: &Path) -> Result<CursorCliInspection> {
    let _guard = CURSOR_CLI_LOCK.lock();
    let env_path = env_file_path()?;
    let targets = target_shell_profiles()?;
    apply_in(&targets, &env_path, proxy_url, ca_path)?;
    let recorded: Vec<PathBuf> = targets.iter().map(|(p, _)| p.clone()).collect();
    write_recorded_rc_paths(&recorded);
    inspect_in(&targets, &env_path, proxy_url)
}

pub(crate) fn remove() -> Result<CursorCliInspection> {
    let _guard = CURSOR_CLI_LOCK.lock();
    let env_path = env_file_path()?;
    let mut targets = target_shell_profiles()?;
    for recorded in read_recorded_rc_paths() {
        if !targets.iter().any(|(path, _)| path == &recorded) {
            targets.push((recorded, ShellKind::Posix));
        }
    }
    remove_in(&targets, &env_path)?;
    if let Ok(record_path) = managed_rc_record_path() {
        let _ = remove_if_exists(&record_path);
    }
    inspect_in(&targets, &env_path, None)
}

pub(crate) fn inspect(proxy_url: Option<&str>) -> Result<CursorCliInspection> {
    let _guard = CURSOR_CLI_LOCK.lock();
    let env_path = env_file_path()?;
    let targets = target_shell_profiles()?;
    inspect_in(&targets, &env_path, proxy_url)
}

fn apply_in(
    targets: &[(PathBuf, ShellKind)],
    env_path: &Path,
    proxy_url: Option<&str>,
    ca_path: &Path,
) -> Result<()> {
    if let Some(url) = proxy_url.filter(|u| !u.trim().is_empty()) {
        atomic_write_text(env_path, &render_env_file(url, ca_path))?;
    } else {
        remove_if_exists(env_path)?;
    }
    for (rc_path, shell) in targets {
        let existing = read_optional_text(rc_path)?;
        let block = render_wrapper_block(*shell, env_path);
        let updated = upsert_marked_block(existing.as_deref(), &block);
        if existing.as_deref() != Some(updated.as_str()) {
            atomic_write_text(rc_path, &updated)?;
        }
    }
    Ok(())
}

fn remove_in(targets: &[(PathBuf, ShellKind)], env_path: &Path) -> Result<()> {
    remove_if_exists(env_path)?;
    for (rc_path, _) in targets {
        let Some(existing) = read_optional_text(rc_path)? else {
            continue;
        };
        if !has_marked_block(&existing) {
            continue;
        }
        let cleaned = strip_marked_block(&existing);
        if cleaned != existing {
            atomic_write_text(rc_path, &cleaned)?;
        }
    }
    Ok(())
}

fn inspect_in(
    targets: &[(PathBuf, ShellKind)],
    env_path: &Path,
    proxy_url: Option<&str>,
) -> Result<CursorCliInspection> {
    let mut wrapped_any = false;
    let mut all_match = !targets.is_empty();
    let mut profile_paths = Vec::with_capacity(targets.len());
    for (rc_path, shell) in targets {
        profile_paths.push(rc_path.display().to_string());
        let expected = render_wrapper_block(*shell, env_path);
        match read_optional_text(rc_path)? {
            Some(content) if has_marked_block(&content) => {
                wrapped_any = true;
                if !content.contains(&expected) {
                    all_match = false;
                }
            }
            _ => {
                all_match = false;
            }
        }
    }
    let env_ready = match proxy_url.filter(|u| !u.trim().is_empty()) {
        Some(url) => fs::read_to_string(env_path)
            .ok()
            .is_some_and(|raw| raw.contains(url)),
        None => true,
    };
    let state = if !wrapped_any {
        HarnessConfigState::NotTakenOver
    } else if all_match && env_ready {
        HarnessConfigState::Applied
    } else {
        HarnessConfigState::PortMismatch
    };
    Ok(CursorCliInspection {
        state,
        profile_paths,
        env_file_path: env_path.display().to_string(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn posix_wrapper_apply_and_remove_preserves_user_rc_exactly() {
        let dir = tempfile::tempdir().unwrap();
        let rc = dir.path().join(".zshrc");
        let env_file = dir.path().join("cursor-agent-proxy.env");
        let ca = dir.path().join("ca.pem");
        let original = "export PATH=\"$HOME/bin:$PATH\"\nalias ll='ls -la'\n";
        fs::write(&rc, original).unwrap();

        let targets = vec![(rc.clone(), ShellKind::Posix)];
        apply_in(&targets, &env_file, Some("http://127.0.0.1:54321"), &ca).unwrap();

        let after_apply = fs::read_to_string(&rc).unwrap();
        assert!(after_apply.starts_with(original));
        assert!(after_apply.contains(START_MARKER));
        assert!(after_apply.contains("command cursor-agent \"$@\""));
        assert!(env_file.is_file());
        let env_text = fs::read_to_string(&env_file).unwrap();
        assert!(env_text.contains("HTTPS_PROXY='http://127.0.0.1:54321'"));
        assert!(env_text.contains("https_proxy='http://127.0.0.1:54321'"));
        assert!(env_text.contains("http_proxy='http://127.0.0.1:54321'"));
        assert!(env_text.contains("no_proxy='127.0.0.1,localhost,::1'"));
        assert!(env_text.contains("NODE_USE_ENV_PROXY='1'"));
        assert!(env_text.contains("NODE_EXTRA_CA_CERTS="));

        let status = inspect_in(&targets, &env_file, Some("http://127.0.0.1:54321")).unwrap();
        assert_eq!(status.state, HarnessConfigState::Applied);

        // Port mismatch is detected when proxy rotates before env sync.
        let rotated = inspect_in(&targets, &env_file, Some("http://127.0.0.1:59999")).unwrap();
        assert_eq!(rotated.state, HarnessConfigState::PortMismatch);

        // Idempotent reapply updates env file without duplicating shell block.
        apply_in(&targets, &env_file, Some("http://127.0.0.1:59999"), &ca).unwrap();
        let reapplied = fs::read_to_string(&rc).unwrap();
        assert_eq!(reapplied.matches(START_MARKER).count(), 1);

        remove_in(&targets, &env_file).unwrap();
        assert!(!env_file.exists());
        assert_eq!(fs::read_to_string(&rc).unwrap(), original);
        let removed = inspect_in(&targets, &env_file, None).unwrap();
        assert_eq!(removed.state, HarnessConfigState::NotTakenOver);
    }
}
