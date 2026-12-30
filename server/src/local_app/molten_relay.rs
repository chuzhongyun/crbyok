//! Installs, inspects, and removes the opt-in local Molten (Beta Agents Window)
//! SSH/WSL network relay patch in Cursor's `molten/dist/engine/engine.cjs`.
//!
//! Cursor's standalone Beta Agents Window (Molten) launches `agent-host-daemon`
//! on remote SSH/WSL hosts without opening `OpenAgentHostNetworkRelay` and
//! without forwarding `http.proxy`, so remote inference bypasses local CR BYOK
//! and fails with `Unknown model ID` on BYOK/plugin models.
//!
//! Because `agent-host-daemon` already implements the server side of
//! `agent.v1.AgentHostNetworkService`, opting in to patching Molten's local
//! `engine.cjs` transport wrapper lets the local Mac/PC carry remote SSH/WSL
//! inference calls back through CR BYOK without installing anything on the
//! remote server. Leaving this switch off keeps `Cursor.app` completely
//! untouched so code signatures and auto-updates remain intact.

use std::{
    collections::HashMap,
    env, fs,
    net::SocketAddr,
    path::{Path, PathBuf},
    sync::OnceLock,
    time::SystemTime,
};

use parking_lot::Mutex;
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
const NATIVE_RELAY_SYMBOL: &str = "OpenAgentHostNetworkRelay";
const RELAY_CONFIG_FILE: &str = "molten-relay.json";
const ENGINE_RELATIVE_PATH: &str = "molten/dist/engine/engine.cjs";

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum MoltenRelayState {
    #[default]
    Disabled,
    PendingTakeover,
    Applied,
    Outdated,
    NativeSupported,
    NotInstalled,
    PermissionDenied,
    UnsupportedBundle,
}

#[derive(Serialize)]
struct RelayConfig {
    backend_url: String,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum PatchOutcome {
    Applied,
    AlreadyCurrent,
    NativeSupported,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum EngineProbe {
    NativeSupported,
    PatchedCurrent,
    PatchableUnapplied,
    UnsupportedBundle,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum InstallFailureKind {
    PermissionDenied,
    UnsupportedBundle,
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct FileStamp {
    len: u64,
    modified: Option<SystemTime>,
    config_path: Option<PathBuf>,
}

struct CachedProbe {
    stamp: FileStamp,
    probe: EngineProbe,
}

fn probe_cache() -> &'static Mutex<HashMap<PathBuf, CachedProbe>> {
    static CACHE: OnceLock<Mutex<HashMap<PathBuf, CachedProbe>>> = OnceLock::new();
    CACHE.get_or_init(|| Mutex::new(HashMap::new()))
}

fn last_install_failure() -> &'static Mutex<Option<InstallFailureKind>> {
    static FAILURE: OnceLock<Mutex<Option<InstallFailureKind>>> = OnceLock::new();
    FAILURE.get_or_init(|| Mutex::new(None))
}

fn set_last_install_failure(failure: Option<InstallFailureKind>) {
    *last_install_failure().lock() = failure;
}

fn clear_probe_cache_for(path: &Path) {
    probe_cache().lock().remove(path);
}

/// Writes the local relay backend pointer and patches every installed Cursor
/// `molten/dist/engine/engine.cjs` that is present, writable, and not already
/// natively supporting `OpenAgentHostNetworkRelay`.
///
/// Failures (missing Molten, read-only install dir, unrecognized Cursor bundle)
/// are logged as warnings and returned as structured [`MoltenRelayState`]
/// without failing overall Cursor takeover.
pub(super) fn install(backend_addr: SocketAddr) -> MoltenRelayState {
    set_last_install_failure(None);
    let config_path = match relay_config_path() {
        Ok(path) => path,
        Err(error) => {
            tracing::warn!(%error, "could not resolve CR BYOK data dir for Molten SSH relay");
            return MoltenRelayState::UnsupportedBundle;
        }
    };
    let candidates = candidate_engine_paths();
    let state = install_in(&candidates, &config_path, backend_addr);
    match state {
        MoltenRelayState::PermissionDenied => {
            set_last_install_failure(Some(InstallFailureKind::PermissionDenied));
        }
        MoltenRelayState::UnsupportedBundle => {
            set_last_install_failure(Some(InstallFailureKind::UnsupportedBundle));
        }
        _ => {}
    }
    state
}

fn install_in(
    candidates: &[PathBuf],
    config_path: &Path,
    backend_addr: SocketAddr,
) -> MoltenRelayState {
    let existing: Vec<&PathBuf> = candidates.iter().filter(|path| path.is_file()).collect();
    if existing.is_empty() {
        let _ = remove_file_if_exists(config_path);
        return MoltenRelayState::NotInstalled;
    }

    let mut applied_count = 0usize;
    let mut native_count = 0usize;
    let mut permission_denied = false;
    let mut unsupported = false;

    for engine_path in &existing {
        match install_at(engine_path, config_path) {
            Ok(PatchOutcome::Applied) => {
                applied_count += 1;
                tracing::info!(
                    path = %engine_path.display(),
                    "installed CR BYOK Molten SSH network relay patch"
                );
            }
            Ok(PatchOutcome::AlreadyCurrent) => {
                applied_count += 1;
            }
            Ok(PatchOutcome::NativeSupported) => {
                native_count += 1;
                tracing::info!(
                    path = %engine_path.display(),
                    "Cursor Molten engine natively supports OpenAgentHostNetworkRelay; skipping patch"
                );
            }
            Err(error) => {
                if error.kind() == std::io::ErrorKind::PermissionDenied {
                    permission_denied = true;
                } else {
                    unsupported = true;
                }
                tracing::warn!(
                    %error,
                    path = %engine_path.display(),
                    "could not patch Cursor Molten engine for SSH network relay"
                );
            }
        }
    }

    if applied_count > 0 {
        if let Err(error) = write_relay_config(config_path, backend_addr) {
            tracing::warn!(
                %error,
                path = %config_path.display(),
                "could not write Molten SSH relay config"
            );
            return if error.kind() == std::io::ErrorKind::PermissionDenied {
                MoltenRelayState::PermissionDenied
            } else {
                MoltenRelayState::UnsupportedBundle
            };
        }
        return MoltenRelayState::Applied;
    }

    let _ = remove_file_if_exists(config_path);

    if native_count == existing.len() {
        MoltenRelayState::NativeSupported
    } else if permission_denied {
        MoltenRelayState::PermissionDenied
    } else if unsupported {
        MoltenRelayState::UnsupportedBundle
    } else {
        MoltenRelayState::NotInstalled
    }
}

/// Removes the local relay config pointer and restores every patched
/// `molten/dist/engine/engine.cjs` back to its exact original contents.
pub(super) fn remove() {
    set_last_install_failure(None);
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
                    "could not restore Cursor Molten engine after disabling relay"
                );
            }
        }
    }
}

/// Read-only inspection of the local Molten engine files and relay config.
///
/// Uses a `(file_len, modified_time, config_path)` cache so status polling does
/// not re-read Cursor's 10 MB `engine.cjs` on every tick, while still
/// detecting file overwrites immediately after a Cursor update.
pub(super) fn inspect(opted_in: bool, takeover_active: bool) -> MoltenRelayState {
    let candidates = candidate_engine_paths();
    let config_path = relay_config_path().ok();
    let last_failure = *last_install_failure().lock();
    inspect_in(
        &candidates,
        config_path.as_deref(),
        opted_in,
        takeover_active,
        last_failure,
    )
}

fn inspect_in(
    candidates: &[PathBuf],
    config_path: Option<&Path>,
    opted_in: bool,
    takeover_active: bool,
    last_failure: Option<InstallFailureKind>,
) -> MoltenRelayState {
    let existing: Vec<&PathBuf> = candidates.iter().filter(|path| path.is_file()).collect();
    if existing.is_empty() {
        return MoltenRelayState::NotInstalled;
    }

    let mut native_count = 0usize;
    let mut patched_current_count = 0usize;
    let mut patchable_unapplied_count = 0usize;
    let mut unsupported_count = 0usize;
    let mut permission_denied_count = 0usize;

    for engine_path in &existing {
        match probe_engine_file(engine_path, config_path) {
            Ok(EngineProbe::NativeSupported) => native_count += 1,
            Ok(EngineProbe::PatchedCurrent) => patched_current_count += 1,
            Ok(EngineProbe::PatchableUnapplied) => patchable_unapplied_count += 1,
            Ok(EngineProbe::UnsupportedBundle) => unsupported_count += 1,
            Err(error) if error.kind() == std::io::ErrorKind::PermissionDenied => {
                permission_denied_count += 1;
            }
            Err(_) => unsupported_count += 1,
        }
    }

    if native_count == existing.len() {
        return MoltenRelayState::NativeSupported;
    }

    if !opted_in {
        return MoltenRelayState::Disabled;
    }

    if !takeover_active {
        return MoltenRelayState::PendingTakeover;
    }

    let config_exists = config_path.is_some_and(Path::is_file);
    if patched_current_count > 0 && config_exists {
        return MoltenRelayState::Applied;
    }
    if permission_denied_count > 0 || last_failure == Some(InstallFailureKind::PermissionDenied) {
        return MoltenRelayState::PermissionDenied;
    }
    if patchable_unapplied_count > 0 || (patched_current_count > 0 && !config_exists) {
        return MoltenRelayState::Outdated;
    }
    if unsupported_count > 0 || last_failure == Some(InstallFailureKind::UnsupportedBundle) {
        return MoltenRelayState::UnsupportedBundle;
    }
    MoltenRelayState::NotInstalled
}

fn probe_engine_file(
    engine_path: &Path,
    config_path: Option<&Path>,
) -> std::io::Result<EngineProbe> {
    let meta = fs::metadata(engine_path)?;
    let stamp = FileStamp {
        len: meta.len(),
        modified: meta.modified().ok(),
        config_path: config_path.map(Path::to_path_buf),
    };
    if let Some(cached) = probe_cache().lock().get(engine_path) {
        if cached.stamp == stamp {
            return Ok(cached.probe);
        }
    }

    let source = fs::read_to_string(engine_path)?;
    let probe = classify_engine_source(&source, config_path);
    probe_cache()
        .lock()
        .insert(engine_path.to_path_buf(), CachedProbe { stamp, probe });
    Ok(probe)
}

fn classify_engine_source(source: &str, config_path: Option<&Path>) -> EngineProbe {
    let clean = unpatch_engine_source(source);
    if has_native_network_relay(&clean) {
        return EngineProbe::NativeSupported;
    }
    let Some(config_path) = config_path else {
        return match find_transport_wrapper_anchor(&clean) {
            Ok(_) => EngineProbe::PatchableUnapplied,
            Err(_) => EngineProbe::UnsupportedBundle,
        };
    };
    match patch_clean_source(&clean, config_path) {
        Ok(expected) if expected == source => EngineProbe::PatchedCurrent,
        Ok(_) => EngineProbe::PatchableUnapplied,
        Err(_) => EngineProbe::UnsupportedBundle,
    }
}

fn has_native_network_relay(clean_source: &str) -> bool {
    clean_source.contains(NATIVE_RELAY_SYMBOL)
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
    let clean = unpatch_engine_source(&original);
    if has_native_network_relay(&clean) {
        if clean != original {
            atomic_write(engine_path, clean.as_bytes())?;
            clear_probe_cache_for(engine_path);
        }
        return Ok(PatchOutcome::NativeSupported);
    }

    let patched = patch_clean_source(&clean, config_path)?;
    if patched == original {
        return Ok(PatchOutcome::AlreadyCurrent);
    }
    atomic_write(engine_path, patched.as_bytes())?;
    clear_probe_cache_for(engine_path);
    Ok(PatchOutcome::Applied)
}

fn remove_at(engine_path: &Path) -> std::io::Result<bool> {
    let current = fs::read_to_string(engine_path)?;
    let restored = unpatch_engine_source(&current);
    if restored == current {
        return Ok(false);
    }
    atomic_write(engine_path, restored.as_bytes())?;
    clear_probe_cache_for(engine_path);
    Ok(true)
}

#[cfg(test)]
fn patch_engine_source(source: &str, config_path: &Path) -> std::io::Result<String> {
    let clean = unpatch_engine_source(source);
    patch_clean_source(&clean, config_path)
}

fn patch_clean_source(clean: &str, config_path: &Path) -> std::io::Result<String> {
    let anchor = find_transport_wrapper_anchor(clean)?;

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
    use std::{
        net::{Ipv4Addr, SocketAddr, SocketAddrV4},
        path::Path,
    };

    use super::{
        inspect_in, install_at, install_in, patch_engine_source, remove_at, unpatch_engine_source,
        InstallFailureKind, MoltenRelayState, PatchOutcome, HOOK_START_MARKER, RUNTIME_END_MARKER,
        RUNTIME_START_MARKER,
    };

    const SAMPLE_ENGINE: &str = r#""use strict";!function(){console.log("init")}();function Uv(n,e){return SQt(Kse(n),e)}function HP(n,e){return SQt(aJt(n),e)}function yQt(n,e,t,r){return Object.assign(n,{rpc:`${e.typeName}/${t.name}`,reach:r})}function SQt(n,e){return{unary:(t,r,s,o,i,a,l)=>n.unary(t,r,s,o,i,a,l).catch(u=>{throw yQt(u,t,r,e)}),stream:(t,r,s,o,i,a,l)=>n.stream(t,r,s,o,i,a,l).then(u=>({...u,message:gle(u.message,{onError:c=>yQt(c,t,r,e)})}),u=>{throw yQt(u,t,r,e)})}}"#;

    const SAMPLE_NATIVE_ENGINE: &str = r#""use strict";!function(){console.log("OpenAgentHostNetworkRelay")}();function SQt(n,e){return{unary:(t,r,s,o,i,a,l)=>n.unary(t,r,s,o,i,a,l).catch(u=>{throw u}),stream:(t,r,s,o,i,a,l)=>n.stream(t,r,s,o,i,a,l).then(u=>u)}}"#;

    fn loopback_addr() -> SocketAddr {
        SocketAddr::V4(SocketAddrV4::new(Ipv4Addr::LOCALHOST, 18080))
    }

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

    #[test]
    fn native_network_relay_skips_patching_and_strips_stale_markers() {
        let dir = tempfile::tempdir().unwrap();
        let engine = dir.path().join("engine.cjs");
        let config = dir.path().join("molten-relay.json");
        let stale_patched =
            format!("{RUNTIME_START_MARKER}/*stale*/{RUNTIME_END_MARKER}{SAMPLE_NATIVE_ENGINE}");
        std::fs::write(&engine, stale_patched).unwrap();

        assert_eq!(
            install_in(std::slice::from_ref(&engine), &config, loopback_addr()),
            MoltenRelayState::NativeSupported
        );
        assert_eq!(
            std::fs::read_to_string(&engine).unwrap(),
            SAMPLE_NATIVE_ENGINE
        );
        assert!(!config.exists());
        assert_eq!(
            inspect_in(
                std::slice::from_ref(&engine),
                Some(&config),
                false,
                false,
                None
            ),
            MoltenRelayState::NativeSupported
        );
    }

    #[test]
    fn inspect_tracks_disabled_pending_applied_outdated_and_failures() {
        let dir = tempfile::tempdir().unwrap();
        let engine = dir.path().join("engine.cjs");
        let config = dir.path().join("molten-relay.json");

        assert_eq!(
            inspect_in(
                std::slice::from_ref(&engine),
                Some(&config),
                false,
                false,
                None
            ),
            MoltenRelayState::NotInstalled
        );

        std::fs::write(&engine, SAMPLE_ENGINE).unwrap();
        assert_eq!(
            inspect_in(
                std::slice::from_ref(&engine),
                Some(&config),
                false,
                true,
                None
            ),
            MoltenRelayState::Disabled
        );
        assert_eq!(
            inspect_in(
                std::slice::from_ref(&engine),
                Some(&config),
                true,
                false,
                None
            ),
            MoltenRelayState::PendingTakeover
        );

        assert_eq!(
            install_in(std::slice::from_ref(&engine), &config, loopback_addr()),
            MoltenRelayState::Applied
        );
        assert_eq!(
            inspect_in(
                std::slice::from_ref(&engine),
                Some(&config),
                true,
                true,
                None
            ),
            MoltenRelayState::Applied
        );

        // Simulate Cursor auto-update overwriting engine.cjs with a fresh unpatched copy.
        std::fs::write(&engine, SAMPLE_ENGINE).unwrap();
        assert_eq!(
            inspect_in(
                std::slice::from_ref(&engine),
                Some(&config),
                true,
                true,
                None
            ),
            MoltenRelayState::Outdated
        );

        // Permission failure remembered from last install attempt surfaces cleanly.
        assert_eq!(
            inspect_in(
                std::slice::from_ref(&engine),
                Some(&config),
                true,
                true,
                Some(InstallFailureKind::PermissionDenied)
            ),
            MoltenRelayState::PermissionDenied
        );
    }

    #[cfg(unix)]
    #[test]
    fn read_only_directory_reports_permission_denied() {
        use std::os::unix::fs::PermissionsExt;

        let dir = tempfile::tempdir().unwrap();
        let ro_dir = dir.path().join("ro");
        std::fs::create_dir(&ro_dir).unwrap();
        let engine = ro_dir.join("engine.cjs");
        let config = dir.path().join("molten-relay.json");
        std::fs::write(&engine, SAMPLE_ENGINE).unwrap();
        std::fs::set_permissions(&ro_dir, std::fs::Permissions::from_mode(0o555)).unwrap();

        let outcome = install_in(std::slice::from_ref(&engine), &config, loopback_addr());
        std::fs::set_permissions(&ro_dir, std::fs::Permissions::from_mode(0o755)).unwrap();

        assert_eq!(outcome, MoltenRelayState::PermissionDenied);
        assert_eq!(std::fs::read_to_string(&engine).unwrap(), SAMPLE_ENGINE);
    }
}
