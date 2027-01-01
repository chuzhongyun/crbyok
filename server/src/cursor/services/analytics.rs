//! Implements Cursor analytics endpoints and event handling.
use axum::{
    body::{Body, Bytes},
    extract::Extension,
    http::{header, HeaderValue, Request, Response, StatusCode},
};
use base64::{engine::general_purpose::STANDARD, Engine};
use bytes::{BufMut, BytesMut};
use prost::Message;
use serde_json::{json, Map, Value};
use sha2::{Digest, Sha256};

use crate::{api::cursor::proxy, Error, Result};

const AGENT_RETRIES_GATE: &str = "nal_agent_retries";
/// Selects the client's local agent loop, which speaks the newer
/// `aiserver.v1.RunInference*` messages instead of `agent.v1.AgentRunRequest`.
/// This bridge only decodes the classic loop, so the gate is forced off and the
/// client keeps sending `AgentRunRequest` on the backend loop.
const LOCAL_LOOP_GATE: &str = "agent_host_local_loop";
/// Gates the client-side dispatch of background (Multitask) subagent
/// completion notifications. Without it the client never sends
/// `BackgroundTaskCompletionAction`, and a backgrounded subagent that finishes
/// leaves the parent conversation silent.
const LONG_RUNNING_JOBS_GATE: &str = "long_running_jobs";
/// Gates the agent store sync client; some agent-host transports only connect
/// their sync channel while it is on.
const AGENT_STORE_SYNC_GATE: &str = "agent_store_sync_client";
/// Gates the agent host transport itself on newer clients.
const CURSOR_AGENT_HOST_GATE: &str = "cursor_agent_host";
/// Enables `OpenAgentHostNetworkRelay` so remote SSH / WSL / DevContainer
/// `agent-host-daemon` instances relay backend inference calls back through
/// the local Cursor window (`http.proxy` -> CR BYOK) instead of dialing
/// `api2.cursor.sh` directly from the remote machine.
const DAEMON_NETWORK_RELAY_GATE: &str = "agent_host_daemon_network_relay";
/// Gates Cursor's built-in Remote Control V2 host (`molten/engine.cjs` & Glass UI).
/// Required so Cursor reads `GetRemoteControlV2UserSettings` and establishes
/// `RemoteAgentHostPresenceService/ConnectTarget` when CR BYOK remote control is on.
const REMOTE_AGENT_HOST_GLASS_GATE: &str = "remote_agent_host_glass";
const REMOTE_AGENT_HOST_MOBILE_GATE: &str = "remote_agent_host_mobile";
const REMOTE_AGENT_HOST_QR_PAIRING_GATE: &str = "remote_agent_host_qr_pairing";
const LOCAL_COMPUTER_USE_GATE: &str = "local_computer_use";
const LOCAL_COMPUTER_USE_MANIFEST_CONFIG: &str = "local_computer_use_sidecar_manifest";
const COMPUTER_USE_MANIFEST_URL_ENV: &str = "CRBYOK_COMPUTER_USE_MANIFEST_URL";
const LOCAL_RULE: &str = "local_enabled";
const DISABLED_RULE: &str = "local_disabled";

#[derive(Clone, PartialEq, Message)]
struct BootstrapStatsigResponse {
    #[prost(string, tag = "1")]
    config: String,
    #[prost(uint64, tag = "2")]
    generated_at_ms: u64,
}

pub async fn bootstrap_statsig(
    Extension(upstream): Extension<proxy::CursorProxy>,
    request: Request<Body>,
) -> Result<Response<Body>> {
    let format = BootstrapFormat::from_headers(request.headers());
    match proxy::forward_buffered(&upstream, request).await {
        Ok(response) if response.status.is_success() => match patch_upstream(response) {
            Ok(response) => Ok(response),
            Err(error) => {
                tracing::warn!(%error, "Cursor Statsig bootstrap was invalid; using local bootstrap");
                local_response(format)
            }
        },
        Ok(response) => {
            tracing::warn!(status = %response.status, "Cursor Statsig bootstrap was rejected; using local bootstrap");
            local_response(format)
        }
        Err(error) => {
            tracing::warn!(%error, "Cursor Statsig bootstrap was unavailable; using local bootstrap");
            local_response(format)
        }
    }
}

fn patch_upstream(mut response: proxy::BufferedResponse) -> Result<Response<Body>> {
    if let Some(enc) = response.headers.remove("content-encoding") {
        if enc == "gzip" {
            response.body = inflate(&response.body)?;
        } else if enc != "identity" {
            return Err(Error::Protocol("unsupported Statsig HTTP encoding".into()));
        }
    }
    let encoding = response.headers.remove("connect-content-encoding");
    if response.body.first() == Some(&1) {
        if response.body.len() < 5
            || encoding.as_ref().is_none_or(|e| e != "gzip")
            || u32::from_be_bytes(response.body[1..5].try_into().unwrap()) as usize
                != response.body.len() - 5
        {
            return Err(Error::Protocol(
                "invalid Statsig compressed envelope".into(),
            ));
        }
        let data = inflate(&response.body[5..])?;
        let mut frame = BytesMut::with_capacity(data.len() + 5);
        frame.put_u8(0);
        frame.put_u32(data.len() as u32);
        frame.extend_from_slice(&data);
        response.body = frame.freeze();
    }
    let (framed, payload) = unary_payload(&response.body)?;
    let format = BootstrapFormat::from_headers(&response.headers);
    let payload = if format.json {
        let mut outer: Value = serde_json::from_slice(payload)?;
        let raw = outer["config"]
            .as_str()
            .ok_or_else(|| Error::Protocol("missing Statsig config string".into()))?;
        outer["config"] = Value::String(patched_config(raw)?);
        serde_json::to_vec(&outer)?
    } else {
        let mut message = BootstrapStatsigResponse::decode(payload)?;
        message.config = patched_config(&message.config)?;
        message.encode_to_vec()
    };
    Ok(response.with_body(encode_unary(payload, framed)))
}

fn patched_config(raw: &str) -> Result<String> {
    let mut config = serde_json::from_str::<Value>(raw)?;
    apply_overrides(&mut config)?;
    Ok(serde_json::to_string(&config)?)
}

#[derive(Default, Clone, Copy)]
struct BootstrapFormat {
    json: bool,
    framed: bool,
}

impl BootstrapFormat {
    fn from_headers(headers: &axum::http::HeaderMap) -> Self {
        let media = headers
            .get(header::CONTENT_TYPE)
            .and_then(|v| v.to_str().ok())
            .unwrap_or_default()
            .split(';')
            .next()
            .unwrap_or_default()
            .trim()
            .to_ascii_lowercase();
        Self {
            json: matches!(
                media.as_str(),
                "application/json" | "application/connect+json"
            ),
            framed: matches!(
                media.as_str(),
                "application/connect+json" | "application/connect+proto"
            ),
        }
    }

    fn content_type(self) -> &'static str {
        match (self.json, self.framed) {
            (false, false) => "application/proto",
            (false, true) => "application/connect+proto",
            (true, false) => "application/json",
            (true, true) => "application/connect+json",
        }
    }
}

fn local_response(format: BootstrapFormat) -> Result<Response<Body>> {
    let generated_at_ms = chrono::Utc::now().timestamp_millis() as u64;
    let mut config = json!({
        "feature_gates": {},
        "dynamic_configs": {},
        "layer_configs": {},
        "user": {
            "userID": "local_ultra",
            "customIDs": { "localUserID": "local_ultra" }
        },
        "has_updates": true,
        // The client hashes gate names with djb2 when told to, and some read
        // paths only look at the hashed key, so the local bootstrap uses the
        // same scheme as the patched upstream one.
        "hash_used": "djb2",
        "sdkParams": {
            "stableID": "local_ultra",
            "disableDiagnosticsLogging": true
        },
        "time": generated_at_ms
    });
    apply_overrides(&mut config)?;
    apply_local_computer_use(&mut config)?;
    let message = BootstrapStatsigResponse {
        config: serde_json::to_string(&config)?,
        generated_at_ms,
    };
    let payload = if format.json {
        serde_json::to_vec(
            &json!({"config":message.config,"generatedAtMs":generated_at_ms.to_string()}),
        )?
    } else {
        message.encode_to_vec()
    };
    let body = encode_unary(payload, format.framed);
    let mut response = Response::new(Body::from(body.clone()));
    *response.status_mut() = StatusCode::OK;
    response.headers_mut().insert(
        header::CONTENT_TYPE,
        HeaderValue::from_static(format.content_type()),
    );
    response.headers_mut().insert(
        header::CONTENT_LENGTH,
        body.len()
            .to_string()
            .parse()
            .expect("body length is a valid header value"),
    );
    Ok(response)
}

/// Forces every gate whose default would break this bridge.
fn apply_overrides(config: &mut Value) -> Result<()> {
    set_gate(config, AGENT_RETRIES_GATE, true)?;
    set_gate(config, LONG_RUNNING_JOBS_GATE, true)?;
    set_gate(config, AGENT_STORE_SYNC_GATE, true)?;
    set_gate(config, CURSOR_AGENT_HOST_GATE, true)?;
    set_gate(config, DAEMON_NETWORK_RELAY_GATE, true)?;
    set_gate(config, REMOTE_AGENT_HOST_GLASS_GATE, true)?;
    set_gate(config, REMOTE_AGENT_HOST_MOBILE_GATE, true)?;
    set_gate(config, REMOTE_AGENT_HOST_QR_PAIRING_GATE, true)?;
    set_gate(config, LOCAL_LOOP_GATE, false)?;
    Ok(())
}

fn set_gate(config: &mut Value, name: &str, value: bool) -> Result<()> {
    let gate_key = statsig_key(config, name);
    let root = config
        .as_object_mut()
        .ok_or_else(|| Error::Protocol("Statsig bootstrap config must be an object".into()))?;
    let gates = root
        .entry("feature_gates")
        .or_insert_with(|| Value::Object(Map::new()))
        .as_object_mut()
        .ok_or_else(|| Error::Protocol("Statsig feature_gates must be an object".into()))?;
    // The client reads gates through different paths on different releases: one
    // resolves the name first, the other looks the hashed key up directly.
    // Writing both forms keeps either lookup working.
    // A cached Molten gate can still use the decimal key after a change
    // to the bootstrap's hash scheme. Don't leave a competing true value.
    if name == LOCAL_LOOP_GATE {
        let legacy = djb2(name);
        if gate_key != legacy && gates.contains_key(&legacy) {
            gates.insert(legacy.clone(), gate(&legacy, value));
        }
    }
    gates.insert(gate_key.clone(), gate(&gate_key, value));
    if gate_key != name {
        gates.insert(name.to_string(), gate(name, value));
    }
    Ok(())
}

fn set_dynamic_config(config: &mut Value, name: &str, value: Value) -> Result<()> {
    let config_key = statsig_key(config, name);
    let root = config
        .as_object_mut()
        .ok_or_else(|| Error::Protocol("Statsig bootstrap config must be an object".into()))?;
    let configs = root
        .entry("dynamic_configs")
        .or_insert_with(|| Value::Object(Map::new()))
        .as_object_mut()
        .ok_or_else(|| Error::Protocol("Statsig dynamic_configs must be an object".into()))?;
    configs.insert(config_key.clone(), dynamic_config(&config_key, &value));
    if config_key != name {
        configs.insert(name.to_string(), dynamic_config(name, &value));
    }
    Ok(())
}

fn dynamic_config(name: &str, value: &Value) -> Value {
    json!({
        "name": name,
        "value": value,
        "rule_id": LOCAL_RULE,
        "ruleID": LOCAL_RULE,
        "group_name": LOCAL_RULE,
        "groupName": LOCAL_RULE,
        "secondary_exposures": [],
        "secondaryExposures": [],
        "undelegated_secondary_exposures": [],
        "undelegatedSecondaryExposures": [],
        "is_device_based": false,
        "isDeviceBased": false,
        "id_type": "userID",
        "idType": "userID"
    })
}

fn apply_local_computer_use(config: &mut Value) -> Result<()> {
    let env_url = std::env::var(COMPUTER_USE_MANIFEST_URL_ENV).ok();
    let installed_path =
        dirs::home_dir().map(|home| home.join(".cursor/computer-use-sidecar/installed.json"));
    apply_local_computer_use_from(config, env_url.as_deref(), installed_path.as_deref())
}

fn apply_local_computer_use_from(
    config: &mut Value,
    env_url: Option<&str>,
    installed_path: Option<&std::path::Path>,
) -> Result<()> {
    let manifest_value = env_url
        .and_then(valid_https_url)
        .map(manifest_config_for_url)
        .or_else(|| installed_path.and_then(read_sidecar_manifest_config));
    if let Some(value) = manifest_value {
        set_gate(config, LOCAL_COMPUTER_USE_GATE, true)?;
        set_dynamic_config(config, LOCAL_COMPUTER_USE_MANIFEST_CONFIG, value)?;
    }
    Ok(())
}

fn valid_https_url(raw: &str) -> Option<&str> {
    let trimmed = raw.trim();
    trimmed
        .starts_with("https://")
        .then_some(trimmed)
        .filter(|url| url.len() > "https://".len())
}

fn platform_arch_key() -> String {
    let os = match std::env::consts::OS {
        "macos" => "darwin",
        "windows" => "win32",
        other => other,
    };
    let arch = match std::env::consts::ARCH {
        "aarch64" => "arm64",
        "x86_64" => "x64",
        other => other,
    };
    format!("{os}-{arch}")
}

fn manifest_config_for_url(url: &str) -> Value {
    let mut map = Map::new();
    map.insert("url".into(), Value::String(url.to_owned()));
    map.insert("manifestUrl".into(), Value::String(url.to_owned()));
    map.insert(
        platform_arch_key(),
        json!({ "url": url, "manifestUrl": url }),
    );
    Value::Object(map)
}

fn read_sidecar_manifest_config(path: &std::path::Path) -> Option<Value> {
    let raw = std::fs::read_to_string(path).ok()?;
    let parsed: Value = serde_json::from_str(&raw).ok()?;
    let obj = parsed.as_object()?;
    for key in ["manifestUrl", "manifest_url", "url"] {
        if let Some(url) = obj
            .get(key)
            .and_then(Value::as_str)
            .and_then(valid_https_url)
        {
            return Some(manifest_config_for_url(url));
        }
    }
    let platform_key = platform_arch_key();
    if let Some(entry) = obj.get(&platform_key) {
        if let Some(url) = entry.as_str().and_then(valid_https_url) {
            return Some(manifest_config_for_url(url));
        }
        if let Some(url) = entry
            .as_object()
            .and_then(|sub| sub.get("url").or_else(|| sub.get("manifestUrl")))
            .and_then(Value::as_str)
            .and_then(valid_https_url)
        {
            return Some(manifest_config_for_url(url));
        }
    }
    None
}

fn statsig_key(config: &Value, name: &str) -> String {
    match config.get("hash_used").and_then(Value::as_str) {
        Some("none") => name.to_owned(),
        Some("sha256") => STANDARD.encode(Sha256::digest(name.as_bytes())),
        Some("djb2") | None => djb2(name),
        _ => name.to_owned(),
    }
}

/// Matches Statsig's JavaScript `djb2` hash (`workbench.desktop.main.js` `qke`
/// and Molten `engine.cjs` `Zci`): seed 0, `h = (h << 5) - h + codeUnit`
/// (`h * 31 + codeUnit`), rendered as an unsigned 32-bit decimal string.
fn djb2(value: &str) -> String {
    value
        .encode_utf16()
        .fold(0_u32, |hash, character| {
            hash.wrapping_mul(31).wrapping_add(u32::from(character))
        })
        .to_string()
}

fn gate(name: &str, value: bool) -> Value {
    let rule = if value { LOCAL_RULE } else { DISABLED_RULE };
    json!({
        "name": name,
        "value": value,
        "rule_id": rule,
        "ruleID": rule,
        "group_name": rule,
        "groupName": rule,
        "secondary_exposures": [],
        "secondaryExposures": [],
        "undelegated_secondary_exposures": [],
        "undelegatedSecondaryExposures": [],
        "is_device_based": false,
        "isDeviceBased": false,
        "id_type": "userID",
        "idType": "userID"
    })
}

fn inflate(bytes: &[u8]) -> Result<Bytes> {
    use std::io::Read;
    const LIMIT: usize = crate::api::cursor::body::UNARY_LIMIT;
    let mut data = Vec::new();
    flate2::read::MultiGzDecoder::new(bytes)
        .take((LIMIT + 1) as u64)
        .read_to_end(&mut data)?;
    if data.len() > LIMIT {
        return Err(Error::PayloadTooLarge(LIMIT));
    }
    Ok(data.into())
}

fn unary_payload(body: &Bytes) -> Result<(bool, &[u8])> {
    if body.len() < 5 {
        return Ok((false, body));
    }
    let flags = body[0];
    let length = u32::from_be_bytes([body[1], body[2], body[3], body[4]]) as usize;
    if length != body.len() - 5 {
        return Ok((false, body));
    }
    if flags != 0 {
        return Err(Error::Protocol(format!(
            "cannot patch compressed or terminal Statsig frame: flags={flags}"
        )));
    }
    Ok((true, &body[5..]))
}

fn encode_unary(payload: Vec<u8>, framed: bool) -> Bytes {
    if !framed {
        return Bytes::from(payload);
    }
    let mut output = BytesMut::with_capacity(5 + payload.len());
    output.put_u8(0);
    output.put_u32(payload.len() as u32);
    output.extend_from_slice(&payload);
    output.freeze()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn config_with_gates(hash_used: &str) -> Value {
        json!({
            "feature_gates": {},
            "hash_used": hash_used
        })
    }

    #[test]
    fn local_loop_gate_is_forced_off() {
        for hash in ["none", "djb2", "sha256"] {
            let mut config = config_with_gates(hash);
            apply_overrides(&mut config).unwrap();

            let key = statsig_key(&config, LOCAL_LOOP_GATE);
            let entry = &config["feature_gates"][&key];
            assert_eq!(
                entry["value"], false,
                "local loop gate must stay off for hash {hash}"
            );
            assert_eq!(entry["rule_id"], DISABLED_RULE);
        }
    }

    #[test]
    fn agent_retries_gate_stays_enabled() {
        let mut config = config_with_gates("none");
        apply_overrides(&mut config).unwrap();

        let key = statsig_key(&config, AGENT_RETRIES_GATE);
        assert_eq!(config["feature_gates"][&key]["value"], true);
        assert_eq!(config["feature_gates"][&key]["rule_id"], LOCAL_RULE);
    }

    #[test]
    fn overrides_replace_an_upstream_true_value() {
        for hash in [Some("none"), Some("djb2"), None] {
            let mut config = match hash {
                Some(hash_used) => config_with_gates(hash_used),
                None => json!({ "feature_gates": {} }),
            };
            let key = statsig_key(&config, LOCAL_LOOP_GATE);
            config["feature_gates"][&key] = json!({ "name": key, "value": true });
            config["feature_gates"]["1967931573"] = json!({ "value": true });

            apply_overrides(&mut config).unwrap();
            assert_eq!(config["feature_gates"]["1967931573"]["value"], false);

            assert_eq!(
                config["feature_gates"][&key]["value"], false,
                "an upstream rollout must not re-enable the local loop (hash_used={hash:?})"
            );
        }
    }

    /// Values computed with Statsig's JS `djb2` (`h = (h << 5) - h + codeUnit`,
    /// unsigned 32-bit decimal), pinned so a refactor cannot silently drift from
    /// Cursor IDE and Molten's gate lookups.
    #[test]
    fn djb2_matches_the_statsig_variant() {
        assert_eq!(djb2("agent_host_local_loop"), "1967931573");
        assert_eq!(djb2("nal_agent_retries"), "101914982");
        assert_eq!(djb2("long_running_jobs"), "119294905");
        assert_eq!(djb2("agent_store_sync_client"), "1563501783");
        assert_eq!(djb2("cursor_agent_host"), "2516219691");
    }

    #[test]
    fn both_the_hashed_and_the_plain_key_carry_the_gate() {
        let mut config = config_with_gates("djb2");
        apply_overrides(&mut config).unwrap();

        let hashed = djb2(LOCAL_LOOP_GATE);
        for key in [hashed.as_str(), LOCAL_LOOP_GATE] {
            assert_eq!(
                config["feature_gates"][key]["value"], false,
                "gate must be readable under {key}"
            );
        }
    }

    #[test]
    fn the_local_bootstrap_uses_the_hashed_scheme() {
        let response = local_response(Default::default()).unwrap();
        let bytes = tokio::runtime::Builder::new_current_thread()
            .build()
            .unwrap()
            .block_on(axum::body::to_bytes(response.into_body(), 64 * 1024))
            .unwrap();
        let message = BootstrapStatsigResponse::decode(&bytes[..]).unwrap();
        let config: Value = serde_json::from_str(&message.config).unwrap();
        assert_eq!(config["hash_used"], "djb2");
        let hashed = djb2(LOCAL_LOOP_GATE);
        assert_eq!(config["feature_gates"][&hashed]["value"], false);
    }

    #[test]
    fn the_background_completion_gates_are_enabled() {
        for name in [
            LONG_RUNNING_JOBS_GATE,
            AGENT_STORE_SYNC_GATE,
            CURSOR_AGENT_HOST_GATE,
            DAEMON_NETWORK_RELAY_GATE,
        ] {
            let mut config = config_with_gates("djb2");
            apply_overrides(&mut config).unwrap();
            assert_eq!(
                config["feature_gates"][name]["value"], true,
                "{name} must be on or the client never dispatches background completions"
            );
        }
    }

    #[test]
    fn local_computer_use_injects_gate_and_manifest_from_installed_json_or_env() {
        let dir = tempfile::tempdir().unwrap();
        let installed = dir.path().join("installed.json");
        std::fs::write(
            &installed,
            r#"{"manifestUrl": "https://downloads.cursor.com/computer-use/manifest.json"}"#,
        )
        .unwrap();

        let mut config = json!({
            "feature_gates": {},
            "dynamic_configs": {},
            "hash_used": "djb2"
        });
        apply_local_computer_use_from(&mut config, None, Some(&installed)).unwrap();

        let gate_hashed = djb2(LOCAL_COMPUTER_USE_GATE);
        assert_eq!(config["feature_gates"][&gate_hashed]["value"], true);
        assert_eq!(
            config["feature_gates"][LOCAL_COMPUTER_USE_GATE]["value"],
            true
        );

        let manifest_hashed = djb2(LOCAL_COMPUTER_USE_MANIFEST_CONFIG);
        assert_eq!(
            config["dynamic_configs"][&manifest_hashed]["value"]["manifestUrl"],
            "https://downloads.cursor.com/computer-use/manifest.json"
        );
        assert_eq!(
            config["dynamic_configs"][LOCAL_COMPUTER_USE_MANIFEST_CONFIG]["value"]["url"],
            "https://downloads.cursor.com/computer-use/manifest.json"
        );

        // Missing file and no env should leave computer use untouched.
        let mut empty = json!({
            "feature_gates": {},
            "dynamic_configs": {},
            "hash_used": "djb2"
        });
        let missing = dir.path().join("missing.json");
        apply_local_computer_use_from(&mut empty, None, Some(&missing)).unwrap();
        assert!(empty["feature_gates"].as_object().unwrap().is_empty());
        assert!(empty["dynamic_configs"].as_object().unwrap().is_empty());
    }
}

#[cfg(test)]
mod compressed_tests {
    use super::*;
    use std::io::Write;
    fn gz(bytes: &[u8]) -> Vec<u8> {
        let mut e = flate2::write::GzEncoder::new(Vec::new(), Default::default());
        e.write_all(bytes).unwrap();
        e.finish().unwrap()
    }
    #[tokio::test]
    async fn protocol_repair_json_envelope_preserves_outer_fields() {
        let data =
            serde_json::to_vec(&json!({"config":"{\"keep\":1}","generatedAtMs":"123","extra":42}))
                .unwrap();
        let mut headers = axum::http::HeaderMap::new();
        headers.insert(
            "content-type",
            "Application/Connect+Json; charset=utf-8".parse().unwrap(),
        );
        let mut frame = BytesMut::new();
        frame.put_u8(0);
        frame.put_u32(data.len() as u32);
        frame.extend_from_slice(&data);
        let res = patch_upstream(proxy::BufferedResponse {
            status: StatusCode::OK,
            headers,
            body: frame.freeze(),
        })
        .unwrap();
        let body = axum::body::to_bytes(res.into_body(), 1 << 20)
            .await
            .unwrap();
        let (framed, data) = unary_payload(&body).unwrap();
        assert!(framed);
        let value: Value = serde_json::from_slice(data).unwrap();
        assert_eq!(value["extra"], 42);
        let config: Value = serde_json::from_str(value["config"].as_str().unwrap()).unwrap();
        assert_eq!(config["keep"], 1);
        assert!(config["feature_gates"].is_object());
    }
    #[tokio::test]
    async fn nested_compression_is_removed_once_and_other_settings_survive() {
        let data = gz(&BootstrapStatsigResponse {
            config: r#"{"keep":123}"#.into(),
            generated_at_ms: 3,
        }
        .encode_to_vec());
        let mut frame = BytesMut::new();
        frame.put_u8(1);
        frame.put_u32(data.len() as u32);
        frame.extend_from_slice(&data);
        let mut headers = axum::http::HeaderMap::new();
        headers.insert("content-encoding", "gzip".parse().unwrap());
        headers.insert("connect-content-encoding", "gzip".parse().unwrap());
        let res = patch_upstream(proxy::BufferedResponse {
            status: StatusCode::OK,
            headers,
            body: gz(&frame).into(),
        })
        .unwrap();
        assert!(!res.headers().contains_key("content-encoding"));
        assert!(!res.headers().contains_key("connect-content-encoding"));
        let body = axum::body::to_bytes(res.into_body(), 1 << 20)
            .await
            .unwrap();
        let (framed, payload) = unary_payload(&body).unwrap();
        assert!(framed);
        let message = BootstrapStatsigResponse::decode(payload).unwrap();
        assert_eq!(
            serde_json::from_str::<Value>(&message.config).unwrap()["keep"],
            123
        );
        assert!(inflate(&[0, 1, 2]).is_err());
    }
}

#[cfg(test)]
mod bootstrap_http_tests {
    use super::*;
    use axum::{routing::post, Router};

    #[tokio::test]
    async fn bootstrap_follows_client_encoding_on_bad_or_unreachable_upstream() {
        let store = crate::storage::Store::connect("sqlite::memory:")
            .await
            .unwrap();
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let base = format!("http://{}", listener.local_addr().unwrap());
        let service = Router::new()
            .route("/bad", post(|| async { "broken" }))
            .route(
                "/json",
                post(|| async {
                    axum::Json(json!({"config":"{\"preserve\":42}", "unknown":"ok"}))
                }),
            );
        let server = tokio::spawn(async move { axum::serve(listener, service).await.unwrap() });
        let proxy =
            proxy::CursorProxy::for_test_upstream(crate::network::NetworkClients::new(store), base);
        for path in ["/json", "/bad", "/rejected", "/offline"] {
            if path == "/offline" {
                server.abort();
            }
            for media in [
                "application/json",
                "application/connect+json",
                "application/proto",
                "application/connect+proto",
            ] {
                if path == "/json" && media != "application/json" {
                    continue;
                }
                let request = Request::post(path)
                    .header(header::CONTENT_TYPE, media)
                    .body(Body::empty())
                    .unwrap();
                let response = bootstrap_statsig(Extension(proxy.clone()), request)
                    .await
                    .unwrap();
                assert_eq!(response.headers()[header::CONTENT_TYPE], media);
                let length = response.headers()[header::CONTENT_LENGTH]
                    .to_str()
                    .unwrap()
                    .parse::<usize>()
                    .unwrap();
                let body = axum::body::to_bytes(response.into_body(), 1 << 20)
                    .await
                    .unwrap();
                assert_eq!(body.len(), length);
                let (framed, payload) = unary_payload(&body).unwrap();
                assert_eq!(framed, media.contains("connect+"));
                let config: Value = if media.ends_with("json") {
                    let response: Value = serde_json::from_slice(payload).unwrap();
                    if path == "/json" {
                        assert_eq!(response["unknown"], "ok");
                    }
                    serde_json::from_str(response["config"].as_str().unwrap()).unwrap()
                } else {
                    serde_json::from_str(&BootstrapStatsigResponse::decode(payload).unwrap().config)
                        .unwrap()
                };
                assert!(config["feature_gates"].is_object());
                if path == "/json" {
                    assert_eq!(config["preserve"], 42);
                }
            }
        }
    }
}
