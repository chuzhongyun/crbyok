//! Installs and removes the local Molten (Beta Agents Window) SSH network relay
//! patch in Cursor's `molten/dist/engine/engine.cjs`.
//!
//! Cursor's standalone Beta Agents Window (Molten) launches `agent-host-daemon`
//! on remote SSH/WSL hosts without opening `OpenAgentHostNetworkRelay` and
//! without forwarding `http.proxy`, so remote inference bypasses local CR BYOK
//! and fails with `Unknown model ID` on BYOK/plugin models.
//!
//! Because `agent-host-daemon` already implements the server side of
//! `agent.v1.AgentHostNetworkService`, patching Molten's local `engine.cjs`
//! transport wrapper lets the local Mac/PC carry remote SSH/WSL inference calls
//! back through CR BYOK without installing anything on the customer's server.

use std::{
    env, fs,
    net::SocketAddr,
    path::{Path, PathBuf},
    sync::OnceLock,
};

use regex::Regex;
use serde::Serialize;

use crate::{config, Result};

use super::compatibility;

const RELAY_RUNTIME_TEMPLATE: &str = include_str!("molten_relay.js");
const CONFIG_PATH_PLACEHOLDER: &str = "__CRBYOK_RELAY_CONFIG_PATH__";
const RUNTIME_START_MARKER: &str = "/*__CRBYOK_MOLTEN_RELAY_RUNTIME_START_v1__*/";
const RUNTIME_END_MARKER: &str = "/*__CRBYOK_MOLTEN_RELAY_RUNTIME_END_v1__*/";
const HOOK_START_MARKER: &str = "/*__CRBYOK_MOLTEN_RELAY_HOOK_START_v1__*/";
const HOOK_END_MARKER: &str = "/*__CRBYOK_MOLTEN_RELAY_HOOK_END_v1__*/";
const RELAY_CONFIG_FILE: &str = "molten-relay.json";
const ENGINE_RELATIVE_PATH: &str = "molten/dist/engine/engine.cjs";

#[derive(Serialize)]
struct RelayConfig {
    backend_url: String,
}

/// Writes the local relay backend pointer and patches every installed Cursor
/// `molten/dist/engine/engine.cjs` that is present and writable.
///
/// Failures (missing Molten, read-only install dir, unrecognized Cursor bundle)
/// are logged as warnings and never fail overall Cursor takeover.
pub(super) fn install(backend_addr: SocketAddr) {
    let config_path = match relay_config_path() {
        Ok(path) => path,
        Err(error) => {
            tracing::warn!(%error, "could not resolve CR BYOK data dir for Molten SSH relay");
            return;
        }
    };
    if let Err(error) = write_relay_config(&config_path, backend_addr) {
        tracing::warn!(%error, path = %config_path.display(), "could not write Molten SSH relay config");
        return;
    }

    for engine_path in candidate_engine_paths() {
        if !engine_path.is_file() {
            continue;
        }
        match install_at(&engine_path, &config_path) {
            Ok(PatchOutcome::Applied) => {
                tracing::info!(
                    path = %engine_path.display(),
                    "installed CR BYOK Molten SSH network relay patch"
                );
            }
            Ok(PatchOutcome::AlreadyCurrent) => {}
            Err(error) => {
                tracing::warn!(
                    %error,
                    path = %engine_path.display(),
                    "could not patch Cursor Molten engine for SSH network relay"
                );
            }
        }
    }
}

/// Removes the local relay config pointer and restores every patched
/// `molten/dist/engine/engine.cjs` back to its exact original contents.
pub(super) fn remove() {
    if let Ok(config_path) = relay_config_path() {
        if let Err(error) = remove_file_if_exists(&config_path) {
            tracing::warn!(%error, path = %config_path.display(), "could not remove Molten SSH relay config");
        }
    }

    for engine_path in candidate_engine_paths() {
        if !engine_path.is_file() {
            continue;
        }
        match remove_at(&engine_path) {
            Ok(true) => {
                tracing::info!(
                    path = %engine_path.display(),
                    "removed CR BYOK Molten SSH network relay patch"
                );
            }
            Ok(false) => {}
            Err(error) => {
                tracing::warn!(
                    %error,
                    path = %engine_path.display(),
                    "could not restore Cursor Molten engine after disabling takeover"
                );
            }
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum PatchOutcome {
    Applied,
    AlreadyCurrent,
}

fn relay_config_path() -> Result<PathBuf> {
    Ok(config::managed_data_dir()?.join(RELAY_CONFIG_FILE))
}

fn candidate_engine_paths() -> Vec<PathBuf> {
    if let Some(override_path) = env::var_os("CRBYOK_MOLTEN_ENGINE_PATH") {
        if !override_path.is_empty() {
            return vec![PathBuf::from(override_path)];
        }
    }
    // Never mutate the host machine's Cursor.app during unit tests.
    if cfg!(test) {
        return Vec::new();
    }
    compatibility::cursor_app_dirs()
        .into_iter()
        .map(|app_dir| app_dir.join(ENGINE_RELATIVE_PATH))
        .collect()
}

fn write_relay_config(config_path: &Path, backend_addr: SocketAddr) -> std::io::Result<()> {
    if let Some(parent) = config_path.parent() {
        fs::create_dir_all(parent)?;
    }
    let payload = RelayConfig {
        backend_url: format!("http://{backend_addr}"),
    };
    let bytes = serde_json::to_vec(&payload)
        .map_err(|error| std::io::Error::new(std::io::ErrorKind::InvalidData, error))?;
    atomic_write(config_path, &bytes)
}

fn install_at(engine_path: &Path, config_path: &Path) -> std::io::Result<PatchOutcome> {
    let original = fs::read_to_string(engine_path)?;
    let patched = patch_engine_source(&original, config_path)?;
    if patched == original {
        return Ok(PatchOutcome::AlreadyCurrent);
    }
    atomic_write(engine_path, patched.as_bytes())?;
    Ok(PatchOutcome::Applied)
}

fn remove_at(engine_path: &Path) -> std::io::Result<bool> {
    let current = fs::read_to_string(engine_path)?;
    let restored = unpatch_engine_source(&current);
    if restored == current {
        return Ok(false);
    }
    atomic_write(engine_path, restored.as_bytes())?;
    Ok(true)
}

fn patch_engine_source(source: &str, config_path: &Path) -> std::io::Result<String> {
    let clean = unpatch_engine_source(source);
    let anchor = find_transport_wrapper_anchor(&clean)?;

    let config_json = serde_json::to_string(&config_path.to_string_lossy().as_ref())
        .map_err(|error| std::io::Error::new(std::io::ErrorKind::InvalidData, error))?;
    let runtime_block = RELAY_RUNTIME_TEMPLATE
        .trim()
        .replace(CONFIG_PATH_PLACEHOLDER, &config_json);
    let hook_block = format!(
        "{HOOK_START_MARKER}{transport}=globalThis.__crbyokWrapTransport({transport},{reach});{HOOK_END_MARKER}",
        transport = anchor.transport_param,
        reach = anchor.reach_param,
    );

    let runtime_insert_at = if clean.starts_with("\"use strict\";") {
        "\"use strict\";".len()
    } else if clean.starts_with("'use strict';") {
        "'use strict';".len()
    } else {
        0
    };

    let mut out = String::with_capacity(clean.len() + runtime_block.len() + hook_block.len() + 2);
    out.push_str(&clean[..runtime_insert_at]);
    out.push_str(&runtime_block);
    out.push_str(&clean[runtime_insert_at..anchor.hook_insert_at]);
    out.push_str(&hook_block);
    out.push_str(&clean[anchor.hook_insert_at..]);
    Ok(out)
}

fn unpatch_engine_source(source: &str) -> String {
    let without_runtime = strip_marked_blocks(source, RUNTIME_START_MARKER, RUNTIME_END_MARKER);
    strip_marked_blocks(&without_runtime, HOOK_START_MARKER, HOOK_END_MARKER)
}

fn strip_marked_blocks(source: &str, start_marker: &str, end_marker: &str) -> String {
    let mut current = source.to_owned();
    while let Some(start) = current.find(start_marker) {
        let search_from = start + start_marker.len();
        let Some(end_rel) = current[search_from..].find(end_marker) else {
            break;
        };
        let end = search_from + end_rel + end_marker.len();
        current.replace_range(start..end, "");
    }
    current
}

struct WrapperAnchor {
    hook_insert_at: usize,
    transport_param: String,
    reach_param: String,
}

fn wrapper_regex() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| {
        Regex::new(
            r"function\s+[A-Za-z0-9_$]+\(([A-Za-z0-9_$]+),([A-Za-z0-9_$]+)\)\{return\{unary:\(([A-Za-z0-9_$,]+)\)=>([A-Za-z0-9_$]+)\.unary\(([A-Za-z0-9_$,]+)\)\.catch\(",
        )
        .expect("molten wrapper regex must compile")
    })
}

/// Locates Molten's Connect transport error-tagging wrapper:
/// `function SQt(n,e){return{unary:(t,r,s,o,i,a,l)=>n.unary(t,r,s,o,i,a,l).catch(...),stream:(t,r,s,o,i,a,l)=>n.stream(t,r,s,o,i,a,l).then(...)}}`
/// without depending on minified symbol names.
fn find_transport_wrapper_anchor(source: &str) -> std::io::Result<WrapperAnchor> {
    let mut matched = Vec::new();
    for captures in wrapper_regex().captures_iter(source) {
        let full = captures.get(0).expect("group 0 always exists");
        let transport_param = &captures[1];
        let reach_param = &captures[2];
        let unary_args = &captures[3];
        let target_ident = &captures[4];
        let call_args = &captures[5];
        if target_ident != transport_param || call_args != unary_args {
            continue;
        }
        let lookahead_end = (full.end() + 320).min(source.len());
        let lookahead = &source[full.end()..lookahead_end];
        let expected_stream =
            format!(",stream:({unary_args})=>{transport_param}.stream({unary_args}).then(");
        if !lookahead.contains(&expected_stream) {
            continue;
        }
        let open_brace_rel = full
            .as_str()
            .find('{')
            .expect("matched wrapper always contains opening brace");
        matched.push(WrapperAnchor {
            hook_insert_at: full.start() + open_brace_rel + 1,
            transport_param: transport_param.to_owned(),
            reach_param: reach_param.to_owned(),
        });
    }

    match matched.len() {
        1 => Ok(matched.remove(0)),
        0 => Err(std::io::Error::new(
            std::io::ErrorKind::NotFound,
            "Molten transport wrapper anchor not found in engine.cjs",
        )),
        count => Err(std::io::Error::new(
            std::io::ErrorKind::InvalidData,
            format!("expected 1 Molten transport wrapper anchor in engine.cjs, found {count}"),
        )),
    }
}

fn atomic_write(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    let parent = path.parent().ok_or_else(|| {
        std::io::Error::new(std::io::ErrorKind::InvalidInput, "path has no parent dir")
    })?;
    let file_name = path
        .file_name()
        .and_then(|name| name.to_str())
        .unwrap_or("tmp");
    let temp = parent.join(format!(".{file_name}.{}.tmp", uuid::Uuid::new_v4()));
    let existing_perms = fs::metadata(path).ok().map(|meta| meta.permissions());
    fs::write(&temp, bytes)?;
    if let Some(perms) = existing_perms {
        let _ = fs::set_permissions(&temp, perms);
    }
    if let Err(error) = fs::rename(&temp, path) {
        let _ = fs::remove_file(&temp);
        return Err(error);
    }
    Ok(())
}

fn remove_file_if_exists(path: &Path) -> std::io::Result<()> {
    match fs::remove_file(path) {
        Ok(()) => Ok(()),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(error) => Err(error),
    }
}

#[cfg(test)]
mod tests {
    use std::path::Path;

    use super::{
        install_at, patch_engine_source, remove_at, unpatch_engine_source, PatchOutcome,
        HOOK_START_MARKER, RUNTIME_START_MARKER,
    };

    const SAMPLE_ENGINE: &str = r#""use strict";!function(){console.log("init")}();function Uv(n,e){return SQt(Kse(n),e)}function HP(n,e){return SQt(aJt(n),e)}function yQt(n,e,t,r){return Object.assign(n,{rpc:`${e.typeName}/${t.name}`,reach:r})}function SQt(n,e){return{unary:(t,r,s,o,i,a,l)=>n.unary(t,r,s,o,i,a,l).catch(u=>{throw yQt(u,t,r,e)}),stream:(t,r,s,o,i,a,l)=>n.stream(t,r,s,o,i,a,l).then(u=>({...u,message:gle(u.message,{onError:c=>yQt(c,t,r,e)})}),u=>{throw yQt(u,t,r,e)})}}"#;

    #[test]
    fn patches_idempotently_and_restores_exact_original_bytes() {
        let dir = tempfile::tempdir().unwrap();
        let engine = dir.path().join("engine.cjs");
        let config = dir.path().join("molten-relay.json");
        std::fs::write(&engine, SAMPLE_ENGINE).unwrap();

        assert_eq!(install_at(&engine, &config).unwrap(), PatchOutcome::Applied);
        let patched = std::fs::read_to_string(&engine).unwrap();
        assert!(patched.starts_with("\"use strict\";"));
        assert!(patched.contains(RUNTIME_START_MARKER));
        assert!(patched.contains(HOOK_START_MARKER));
        assert!(patched.contains("n=globalThis.__crbyokWrapTransport(n,e);"));

        assert_eq!(
            install_at(&engine, &config).unwrap(),
            PatchOutcome::AlreadyCurrent
        );

        assert!(remove_at(&engine).unwrap());
        assert_eq!(std::fs::read_to_string(&engine).unwrap(), SAMPLE_ENGINE);
        assert!(!remove_at(&engine).unwrap());
    }

    #[test]
    fn survives_minifier_identifier_renames() {
        let renamed = r#""use strict";function FooBar(tr,kind){return{unary:(a,b,c,d,e,f,g)=>tr.unary(a,b,c,d,e,f,g).catch(err=>{throw tag(err,a,b,kind)}),stream:(a,b,c,d,e,f,g)=>tr.stream(a,b,c,d,e,f,g).then(res=>res)}}"#;
        let patched = patch_engine_source(renamed, Path::new("/tmp/relay.json")).unwrap();
        assert!(patched.contains("tr=globalThis.__crbyokWrapTransport(tr,kind);"));
        assert_eq!(unpatch_engine_source(&patched), renamed);
    }

    #[test]
    fn rejects_unrecognized_bundle_without_modifying() {
        let err = patch_engine_source("\"use strict\";console.log(1);", Path::new("/tmp/a.json"))
            .unwrap_err();
        assert_eq!(err.kind(), std::io::ErrorKind::NotFound);
    }
}
