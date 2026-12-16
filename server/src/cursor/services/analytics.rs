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
/// Enables `OpenAgentHostNetworkRelay` so remote SSH/WSL/DevContainer
/// `agent-host-daemon` instances tunnel inference back through the local
/// Cursor window (and local CR BYOK proxy) instead of dialing `api2.cursor.sh`
/// directly from the remote host.
const DAEMON_NETWORK_RELAY_GATE: &str = "agent_host_daemon_network_relay";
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
    match proxy::forward_buffered(&upstream, request).await {
        Ok(response) if response.status.is_success() => match patch_upstream(response) {
            Ok(response) => Ok(response),
            Err(error) => {
                tracing::warn!(%error, "Cursor Statsig bootstrap was invalid; using local bootstrap");
                local_response()
            }
        },
        Ok(response) => {
            tracing::warn!(status = %response.status, "Cursor Statsig bootstrap was rejected; using local bootstrap");
            local_response()
        }
        Err(error) => {
            tracing::warn!(%error, "Cursor Statsig bootstrap was unavailable; using local bootstrap");
            local_response()
        }
    }
}

fn patch_upstream(response: proxy::BufferedResponse) -> Result<Response<Body>> {
    let (framed, payload) = unary_payload(&response.body)?;
    let mut message = BootstrapStatsigResponse::decode(payload)?;
    let mut config = serde_json::from_str::<Value>(&message.config)?;
    apply_overrides(&mut config)?;
    message.config = serde_json::to_string(&config)?;
    Ok(response.with_body(encode_unary(&message, framed)))
}

fn local_response() -> Result<Response<Body>> {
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
    let message = BootstrapStatsigResponse {
        config: serde_json::to_string(&config)?,
        generated_at_ms,
    };
    let body = message.encode_to_vec();
    let mut response = Response::new(Body::from(body.clone()));
    *response.status_mut() = StatusCode::OK;
    response.headers_mut().insert(
        header::CONTENT_TYPE,
        HeaderValue::from_static("application/proto"),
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
    gates.insert(gate_key.clone(), gate(&gate_key, value));
    if gate_key != name {
        gates.insert(name.to_string(), gate(name, value));
    }
    Ok(())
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

fn encode_unary(message: &impl Message, framed: bool) -> Bytes {
    let payload = message.encode_to_vec();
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

            apply_overrides(&mut config).unwrap();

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
        let response = local_response().unwrap();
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
}
