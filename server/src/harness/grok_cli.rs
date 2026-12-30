//! Lossless, reversible `~/.grok/config.toml` marked-block management for Grok CLI (`grok`).
//!
//! Writes custom `[model."<id>"]` entries inside a clearly delimited comment
//! block pointing at CR BYOK's dedicated `/harness/grok/v1` local gateway so
//! user-authored settings outside the block remain completely untouched.

use std::{
    env,
    path::{Path, PathBuf},
};

use control_api::HarnessConfigState;
use parking_lot::Mutex;

use crate::{Error, Result};

use super::journal::{
    atomic_write_text, journal_path, read_journal, read_optional_text, remove_if_exists,
    write_journal,
};

const START_MARKER: &str = "# >>> CR BYOK grok >>>";
const END_MARKER: &str = "# <<< CR BYOK grok <<<";

static GROK_CLI_LOCK: Mutex<()> = Mutex::new(());

#[derive(Clone, Debug)]
pub(crate) struct GrokModelEntry {
    pub(crate) key: String,
    pub(crate) model: String,
    pub(crate) name: String,
    pub(crate) api_backend: String,
    pub(crate) context_window: Option<u64>,
}

#[derive(Clone, Debug)]
pub(crate) struct GrokApplySpec {
    pub(crate) base_url: String,
    pub(crate) token: String,
    pub(crate) models: Vec<GrokModelEntry>,
}

#[derive(Clone, Debug)]
pub(crate) struct GrokCliBinary {
    pub(crate) installed: bool,
    pub(crate) path: Option<String>,
}

#[derive(Clone, Debug)]
pub(crate) struct GrokCliInspection {
    pub(crate) state: HarnessConfigState,
    pub(crate) synced_models: usize,
}

pub(crate) fn grok_home_dir() -> Result<PathBuf> {
    if let Some(grok_home) = env::var_os("GROK_HOME") {
        let dir = PathBuf::from(grok_home);
        if !dir.as_os_str().is_empty() {
            return Ok(dir);
        }
    }
    let home = dirs::home_dir()
        .ok_or_else(|| Error::Config("cannot resolve user home directory".into()))?;
    Ok(home.join(".grok"))
}

pub(crate) fn config_path() -> Result<PathBuf> {
    Ok(grok_home_dir()?.join("config.toml"))
}

pub(crate) fn detect_binary() -> GrokCliBinary {
    let mut candidates = Vec::new();
    if let Some(home) = dirs::home_dir() {
        if cfg!(windows) {
            if let Some(local) = env::var_os("LOCALAPPDATA") {
                candidates.push(PathBuf::from(&local).join("Programs/grok/grok.exe"));
            }
            candidates.push(home.join(".local/bin/grok.exe"));
        } else {
            candidates.push(home.join(".local/bin/grok"));
            candidates.push(PathBuf::from("/opt/homebrew/bin/grok"));
            candidates.push(PathBuf::from("/usr/local/bin/grok"));
        }
    }
    for path in candidates {
        if path.is_file() {
            return GrokCliBinary {
                installed: true,
                path: Some(path.display().to_string()),
            };
        }
    }
    if let Some(path_var) = env::var_os("PATH") {
        let names: &[&str] = if cfg!(windows) {
            &["grok.exe", "grok.cmd", "grok"]
        } else {
            &["grok"]
        };
        for dir in env::split_paths(&path_var) {
            for name in names {
                let candidate = dir.join(name);
                if candidate.is_file() {
                    return GrokCliBinary {
                        installed: true,
                        path: Some(candidate.display().to_string()),
                    };
                }
            }
        }
    }
    GrokCliBinary {
        installed: false,
        path: None,
    }
}

fn toml_quote(value: &str) -> String {
    serde_json::to_string(value).unwrap_or_else(|_| format!("\"{value}\""))
}

fn render_block(spec: &GrokApplySpec) -> String {
    let mut lines = vec![START_MARKER.to_owned()];
    for entry in &spec.models {
        lines.push(format!("[model.{}]", toml_quote(&entry.key)));
        lines.push(format!("model = {}", toml_quote(&entry.model)));
        lines.push(format!("name = {}", toml_quote(&entry.name)));
        lines.push(format!("base_url = {}", toml_quote(&spec.base_url)));
        lines.push(format!("api_key = {}", toml_quote(&spec.token)));
        lines.push(format!("api_backend = {}", toml_quote(&entry.api_backend)));
        if let Some(ctx) = entry.context_window {
            lines.push(format!("context_window = {ctx}"));
        }
        lines.push(String::new());
    }
    lines.push(END_MARKER.to_owned());
    lines.join("\n")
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

fn extract_marked_block(source: &str) -> Option<&str> {
    let start = source.find(START_MARKER)?;
    let rest = &source[start + START_MARKER.len()..];
    let end_rel = rest.find(END_MARKER)?;
    Some(&rest[..end_rel])
}

fn verify_block(block: &str) -> Result<()> {
    let digest = read_journal::<String>(&journal_path("grok-cli-block")?)?;
    if digest.is_some_and(|old| old != block_digest(block)) {
        return Err(Error::Config(
            "Grok CLI managed block changed externally".into(),
        ));
    }
    Ok(())
}
fn block_digest(block: &str) -> String {
    use sha2::{Digest, Sha256};
    hex::encode(Sha256::digest(block.as_bytes()))
}
fn save_block(path: &Path, spec: &GrokApplySpec) -> Result<GrokCliInspection> {
    let result = apply_at(path, spec)?;
    let current = read_optional_text(path)?.unwrap_or_default();
    let block =
        extract_marked_block(&current).ok_or_else(|| Error::Config("missing Grok block".into()))?;
    write_journal(&journal_path("grok-cli-block")?, &block_digest(block))?;
    Ok(result)
}

pub(super) fn refresh(spec: &GrokApplySpec, startup: bool) -> Result<()> {
    let _guard = GROK_CLI_LOCK.lock();
    let path = config_path()?;
    let conflict = || Error::Config("Grok CLI model block changed externally".into());
    let raw = read_optional_text(&path)?.ok_or_else(conflict)?;
    let block = extract_marked_block(&raw).ok_or_else(conflict)?;
    verify_block(block)?;
    for line in block.lines().map(str::trim) {
        if line.starts_with("api_key") && line != format!("api_key = {}", toml_quote(&spec.token)) {
            return Err(conflict());
        }
        if line.starts_with("base_url")
            && line != format!("base_url = {}", toml_quote(&spec.base_url))
            && !(startup
                && line.starts_with("base_url = \"http://127.0.0.1:")
                && line.ends_with("/harness/grok/v1\""))
        {
            return Err(conflict());
        }
    }
    save_block(&path, spec).map(|_| ())
}

pub(crate) fn apply(spec: &GrokApplySpec) -> Result<GrokCliInspection> {
    let _guard = GROK_CLI_LOCK.lock();
    let path = config_path()?;
    save_block(&path, spec)
}

pub(crate) fn remove() -> Result<GrokCliInspection> {
    let _guard = GROK_CLI_LOCK.lock();
    let path = config_path()?;
    let raw = read_optional_text(&path)?.unwrap_or_default();
    let result = if extract_marked_block(&raw).is_some_and(|b| verify_block(b).is_err()) {
        GrokCliInspection {
            state: HarnessConfigState::Conflict,
            synced_models: 0,
        }
    } else {
        remove_at(&path)?
    };
    remove_if_exists(&journal_path("grok-cli-block")?)?;
    Ok(result)
}

pub(crate) fn inspect(expected_base_url: &str) -> Result<GrokCliInspection> {
    let _guard = GROK_CLI_LOCK.lock();
    let path = config_path()?;
    inspect_at(&path, expected_base_url)
}

fn apply_at(path: &Path, spec: &GrokApplySpec) -> Result<GrokCliInspection> {
    let existing = read_optional_text(path)?;
    let block = render_block(spec);
    let updated = upsert_marked_block(existing.as_deref(), &block);
    // Validate that the resulting file parses as valid TOML before writing.
    updated.parse::<toml_edit::DocumentMut>().map_err(|error| {
        Error::Config(format!(
            "failed to render valid ~/.grok/config.toml: {error}"
        ))
    })?;
    if existing.as_deref() != Some(updated.as_str()) {
        atomic_write_text(path, &updated)?;
    }
    inspect_at(path, &spec.base_url)
}

fn remove_at(path: &Path) -> Result<GrokCliInspection> {
    let Some(existing) = read_optional_text(path)? else {
        return Ok(GrokCliInspection {
            state: HarnessConfigState::NotTakenOver,
            synced_models: 0,
        });
    };
    if extract_marked_block(&existing).is_none() {
        return Ok(GrokCliInspection {
            state: HarnessConfigState::NotTakenOver,
            synced_models: 0,
        });
    }
    let cleaned = strip_marked_block(&existing);
    if cleaned != existing {
        atomic_write_text(path, &cleaned)?;
    }
    Ok(GrokCliInspection {
        state: HarnessConfigState::NotTakenOver,
        synced_models: 0,
    })
}

fn inspect_at(path: &Path, expected_base_url: &str) -> Result<GrokCliInspection> {
    let Some(existing) = read_optional_text(path)? else {
        return Ok(GrokCliInspection {
            state: HarnessConfigState::NotTakenOver,
            synced_models: 0,
        });
    };
    let Some(block) = extract_marked_block(&existing) else {
        return Ok(GrokCliInspection {
            state: HarnessConfigState::NotTakenOver,
            synced_models: 0,
        });
    };
    let synced_models = block
        .lines()
        .filter(|line| line.trim_start().starts_with("[model."))
        .count();
    let expected_url_line = format!("base_url = {}", toml_quote(expected_base_url));
    let state = if synced_models == 0 || block.contains(&expected_url_line) {
        HarnessConfigState::Applied
    } else {
        HarnessConfigState::PortMismatch
    };
    Ok(GrokCliInspection {
        state,
        synced_models,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn grok_config_apply_reconcile_and_remove_preserves_user_toml() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("config.toml");
        let original = "[models]\ndefault = \"grok-3\"\n\n[ui]\ntheme = \"dark\"\n";
        std::fs::write(&path, original).unwrap();

        let spec = GrokApplySpec {
            base_url: "http://127.0.0.1:15721/harness/grok/v1".into(),
            token: "secret-token".into(),
            models: vec![
                GrokModelEntry {
                    key: "crbyok/claude-sonnet".into(),
                    model: "Anthropic/claude-sonnet".into(),
                    name: "Claude Sonnet (CR BYOK)".into(),
                    api_backend: "chat_completions".into(),
                    context_window: Some(200_000),
                },
                GrokModelEntry {
                    key: "crbyok/gpt-5".into(),
                    model: "OpenAI/gpt-5".into(),
                    name: "GPT-5 (CR BYOK)".into(),
                    api_backend: "responses".into(),
                    context_window: Some(400_000),
                },
            ],
        };

        let applied = apply_at(&path, &spec).unwrap();
        assert_eq!(applied.state, HarnessConfigState::Applied);
        assert_eq!(applied.synced_models, 2);

        let text = std::fs::read_to_string(&path).unwrap();
        assert!(text.starts_with(original));
        assert!(text.contains("[model.\"crbyok/claude-sonnet\"]"));
        assert!(text.contains("api_backend = \"responses\""));
        assert!(text.parse::<toml_edit::DocumentMut>().is_ok());

        let mismatch = inspect_at(&path, "http://127.0.0.1:19999/harness/grok/v1").unwrap();
        assert_eq!(mismatch.state, HarnessConfigState::PortMismatch);

        let removed = remove_at(&path).unwrap();
        assert_eq!(removed.state, HarnessConfigState::NotTakenOver);
        assert_eq!(std::fs::read_to_string(&path).unwrap(), original);
    }
}
