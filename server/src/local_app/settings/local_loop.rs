//! A standalone Agents Window can start from a cached local-loop gate before
//! the first BootstrapStatsig response. Only touch the sibling override file,
//! never the workbench cache. An explicit proxy restart opts into this repair.
use super::{read_text, write_document};
use crate::Result;
use serde_json::{json, Value};
use std::{fs, path::Path};

const KEY: &str = "agent_host_local_loop";

#[cfg(windows)]
pub(in crate::local_app) fn configure(enable: bool) {
    let Some(home) = dirs::home_dir() else { return };
    let mut roots = vec![home.join(".grok/build-desktop"), home.join(".molten-glass")];
    if let Some(custom) = std::env::var_os("MOLTEN_GLASS_DAEMON_DIR")
        .map(std::path::PathBuf::from)
        .filter(|p| p.is_absolute())
    {
        roots.push(custom.join("build-desktop"));
        roots.push(custom);
    }
    for root in roots {
        for dir in [root.join("cloud-blobs"), root] {
            if apply(&dir, enable).is_err() {
                tracing::warn!("Could not update Cursor local loop override");
            }
        }
    }
}

fn cached_local_loop(dir: &Path) -> bool {
    let Some(data) = read_text(&dir.join("statsig-bootstrap.json"))
        .ok()
        .flatten()
    else {
        return false;
    };
    let Ok(config) = serde_json::from_str::<Value>(&data) else {
        return false;
    };
    let nested = config["data"]
        .as_str()
        .and_then(|s| serde_json::from_str::<Value>(s).ok());
    let Some(gates) = std::iter::once(&config)
        .chain(nested.as_ref())
        .find_map(|v| {
            v["gates"]
                .as_object()
                .or_else(|| v["feature_gates"].as_object())
        })
    else {
        return false;
    };
    gates
        .get(KEY)
        .or_else(|| gates.get("1967931573"))
        .and_then(|gate| gate.as_bool().or_else(|| gate["value"].as_bool()))
        == Some(true)
}

fn apply(dir: &Path, enable: bool) -> Result<()> {
    let file = dir.join("feature-flag-overrides.json");
    let marker = dir.join(".crbyok-local-loop");
    let owned = read_text(&marker)?;
    if enable {
        if owned.is_some() || !cached_local_loop(dir) {
            return Ok(());
        }
    } else if owned.is_none() {
        return Ok(());
    }
    let current = read_text(&file)?;
    let mut values: serde_json::Map<String, Value> =
        serde_json::from_str(current.as_deref().unwrap_or("{}"))?;
    let disabled = json!({"value":false,"expiresAt":null});
    if enable {
        // Only add a missing key. Explicit user overrides always win.
        if values.contains_key(KEY) {
            return Ok(());
        }
        values.insert(KEY.into(), disabled);
        write_document(
            &marker,
            None,
            if current.is_some() {
                "existing"
            } else {
                "created"
            },
        )?;
        if let Err(error) = write_document(
            &file,
            current.as_deref(),
            &serde_json::to_string_pretty(&values)?,
        ) {
            let _ = fs::remove_file(marker);
            return Err(error);
        }
    } else {
        if values.get(KEY) == Some(&disabled) {
            values.remove(KEY);
            if values.is_empty() && owned.as_deref() == Some("created") {
                super::ensure_current(&file, current.as_deref())?;
                fs::remove_file(&file)?;
            } else {
                write_document(
                    &file,
                    current.as_deref(),
                    &serde_json::to_string_pretty(&values)?,
                )?;
            }
        }
        fs::remove_file(marker)?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn reads_molten_and_nested_gates_with_literal_name_precedence() {
        let dir = tempfile::tempdir().unwrap();
        let cache = dir.path().join("statsig-bootstrap.json");
        for gates in [json!({KEY:true}), json!({"1967931573":{"value":true}})] {
            for data in [
                json!({"gates":gates}),
                json!({"data":json!({"feature_gates":gates}).to_string()}),
            ] {
                fs::write(&cache, data.to_string()).unwrap();
                assert!(cached_local_loop(dir.path()));
            }
        }
        fs::write(
            &cache,
            json!({"gates":{KEY:false,"1967931573":true}}).to_string(),
        )
        .unwrap();
        assert!(!cached_local_loop(dir.path()));
    }

    #[test]
    fn cached_gate_repair_is_reversible_and_respects_external_changes() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path();
        let file = path.join("feature-flag-overrides.json");
        apply(path, true).unwrap();
        assert!(!file.exists());
        fs::write(
            path.join("statsig-bootstrap.json"),
            r#"{"feature_gates":{"1967931573":{"value":true}}}"#,
        )
        .unwrap();
        apply(path, true).unwrap();
        let mut v: Value = serde_json::from_str(&fs::read_to_string(&file).unwrap()).unwrap();
        assert_eq!(v[KEY]["value"], false);
        apply(path, false).unwrap();
        assert!(!file.exists());
        apply(path, true).unwrap();
        v["other"] = json!(42);
        fs::write(&file, v.to_string()).unwrap();
        apply(path, false).unwrap();
        assert_eq!(
            serde_json::from_str::<Value>(&fs::read_to_string(&file).unwrap()).unwrap(),
            json!({"other":42})
        );
        v[KEY] = json!(true);
        fs::write(&file, v.to_string()).unwrap();
        apply(path, true).unwrap();
        apply(path, false).unwrap();
        assert_eq!(fs::read_to_string(file).unwrap(), v.to_string());
    }
}
