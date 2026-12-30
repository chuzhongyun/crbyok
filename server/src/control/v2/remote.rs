//! Control API v2 handlers for native mobile remote control (`/remote/*`).
use axum::{
    extract::{Path, State},
    http::StatusCode,
    Json,
};
use control_api as api;

use crate::{
    control::ControlService,
    remote::{
        ActivePairingQr, PendingPairingView, RemoteClientStatusView, RemoteDeviceStatusView,
        RemoteStatusSnapshot,
    },
    storage::{
        RemoteControlSettings, RemoteNotifyProvider, RemoteNotifySettings,
        RemoteNotifySettingsInput, RemoteRelayMode,
    },
};

use super::error::{ApiJson, ApiResult};

pub(super) async fn status(
    State(service): State<ControlService>,
) -> ApiResult<Json<api::RemoteStatus>> {
    let snap = service.remote().status().await?;
    Ok(Json(map_status(snap)))
}

pub(super) async fn get_settings(
    State(service): State<ControlService>,
) -> ApiResult<Json<api::RemoteControlSettings>> {
    Ok(Json(map_settings(service.remote().settings().await?)))
}

pub(super) async fn update_settings(
    State(service): State<ControlService>,
    ApiJson(input): ApiJson<api::RemoteControlSettings>,
) -> ApiResult<Json<api::RemoteControlSettings>> {
    let saved = service
        .remote()
        .update_settings(unmap_settings(input))
        .await?;
    Ok(Json(map_settings(saved)))
}

pub(super) async fn get_notify(
    State(service): State<ControlService>,
) -> ApiResult<Json<api::RemoteNotifySettings>> {
    Ok(Json(map_notify(service.remote().notify_settings().await?)))
}

pub(super) async fn update_notify(
    State(service): State<ControlService>,
    ApiJson(input): ApiJson<api::RemoteNotifySettingsInput>,
) -> ApiResult<Json<api::RemoteNotifySettings>> {
    let saved = service
        .remote()
        .update_notify_settings(unmap_notify_input(input))
        .await?;
    Ok(Json(map_notify(saved)))
}

pub(super) async fn test_notify(State(service): State<ControlService>) -> ApiResult<StatusCode> {
    service.remote().test_notify().await?;
    Ok(StatusCode::NO_CONTENT)
}

pub(super) async fn start_pairing(
    State(service): State<ControlService>,
) -> ApiResult<Json<api::RemotePairingQr>> {
    let qr = service.remote().start_pairing().await?;
    Ok(Json(map_qr(qr)))
}

pub(super) async fn cancel_pairing(State(service): State<ControlService>) -> ApiResult<StatusCode> {
    service.remote().cancel_pairing().await?;
    Ok(StatusCode::NO_CONTENT)
}

pub(super) async fn approve_pairing(
    State(service): State<ControlService>,
) -> ApiResult<StatusCode> {
    service.remote().approve_pairing().await?;
    Ok(StatusCode::NO_CONTENT)
}

pub(super) async fn reject_pairing(State(service): State<ControlService>) -> ApiResult<StatusCode> {
    service.remote().reject_pairing().await?;
    Ok(StatusCode::NO_CONTENT)
}

pub(super) async fn remove_device(
    State(service): State<ControlService>,
    Path(device_id): Path<String>,
) -> ApiResult<StatusCode> {
    let _ = service.remote().remove_device(&device_id).await?;
    Ok(StatusCode::NO_CONTENT)
}

fn map_relay_mode(mode: RemoteRelayMode) -> api::RemoteRelayMode {
    match mode {
        RemoteRelayMode::Auto => api::RemoteRelayMode::Auto,
        RemoteRelayMode::Custom => api::RemoteRelayMode::Custom,
        RemoteRelayMode::DirectOnly => api::RemoteRelayMode::DirectOnly,
    }
}

fn unmap_relay_mode(mode: api::RemoteRelayMode) -> RemoteRelayMode {
    match mode {
        api::RemoteRelayMode::Auto => RemoteRelayMode::Auto,
        api::RemoteRelayMode::Custom => RemoteRelayMode::Custom,
        api::RemoteRelayMode::DirectOnly => RemoteRelayMode::DirectOnly,
    }
}

fn map_settings(src: RemoteControlSettings) -> api::RemoteControlSettings {
    api::RemoteControlSettings {
        enabled: src.enabled,
        lan_discovery: src.lan_discovery,
        device_name: src.device_name,
        relay_mode: map_relay_mode(src.relay_mode),
        custom_relay_url: src.custom_relay_url,
        direct_udp_port: src.direct_udp_port,
        public_address: src.public_address,
        exposed_clients: src.exposed_clients,
    }
}

fn unmap_settings(src: api::RemoteControlSettings) -> RemoteControlSettings {
    RemoteControlSettings {
        enabled: src.enabled,
        lan_discovery: src.lan_discovery,
        device_name: src.device_name,
        relay_mode: unmap_relay_mode(src.relay_mode),
        custom_relay_url: src.custom_relay_url,
        direct_udp_port: src.direct_udp_port,
        public_address: src.public_address,
        exposed_clients: src.exposed_clients,
    }
}

fn map_notify_provider(provider: RemoteNotifyProvider) -> api::RemoteNotifyProvider {
    match provider {
        RemoteNotifyProvider::None => api::RemoteNotifyProvider::None,
        RemoteNotifyProvider::Bark => api::RemoteNotifyProvider::Bark,
        RemoteNotifyProvider::Ntfy => api::RemoteNotifyProvider::Ntfy,
        RemoteNotifyProvider::Webhook => api::RemoteNotifyProvider::Webhook,
    }
}

fn unmap_notify_provider(provider: api::RemoteNotifyProvider) -> RemoteNotifyProvider {
    match provider {
        api::RemoteNotifyProvider::None => RemoteNotifyProvider::None,
        api::RemoteNotifyProvider::Bark => RemoteNotifyProvider::Bark,
        api::RemoteNotifyProvider::Ntfy => RemoteNotifyProvider::Ntfy,
        api::RemoteNotifyProvider::Webhook => RemoteNotifyProvider::Webhook,
    }
}

fn map_notify(src: RemoteNotifySettings) -> api::RemoteNotifySettings {
    api::RemoteNotifySettings {
        enabled: src.enabled,
        provider: map_notify_provider(src.provider),
        endpoint_url: src.endpoint_url,
        notify_needs_input: src.notify_needs_input,
        notify_turn_done: src.notify_turn_done,
        device_endpoints: src.device_endpoints,
        show_title: src.show_title,
        has_secret: src.has_secret,
    }
}

fn unmap_notify_input(src: api::RemoteNotifySettingsInput) -> RemoteNotifySettingsInput {
    RemoteNotifySettingsInput {
        enabled: src.enabled,
        provider: unmap_notify_provider(src.provider),
        endpoint_url: src.endpoint_url,
        notify_needs_input: src.notify_needs_input,
        notify_turn_done: src.notify_turn_done,
        device_endpoints: src.device_endpoints,
        show_title: src.show_title,
        secret: src.secret,
        clear_secret: src.clear_secret,
    }
}

fn map_qr(qr: ActivePairingQr) -> api::RemotePairingQr {
    api::RemotePairingQr {
        uri: qr.uri,
        svg: qr.svg,
        expires_at_secs: qr.expires_at_secs,
    }
}

fn map_pending(pending: PendingPairingView) -> api::RemotePendingPairing {
    api::RemotePendingPairing {
        device_id: pending.device_id,
        name: pending.name,
        platform: pending.platform,
        safety_code: pending.safety_code,
        approval_required: pending.approval_required,
    }
}

fn map_path_kind(kind: remote_link::PathKind) -> api::RemotePathKind {
    match kind {
        remote_link::PathKind::LanDirect => api::RemotePathKind::LanDirect,
        remote_link::PathKind::P2pDirect => api::RemotePathKind::P2pDirect,
        remote_link::PathKind::Relay => api::RemotePathKind::Relay,
        remote_link::PathKind::Unknown => api::RemotePathKind::Unknown,
    }
}

fn map_device(view: RemoteDeviceStatusView) -> api::RemoteDeviceStatus {
    api::RemoteDeviceStatus {
        device_id: view.device.device_id,
        name: view.device.name,
        platform: view.device.platform,
        paired_at_ms: view.device.paired_at_ms,
        last_seen_ms: view.device.last_seen_ms,
        online: view.online,
        away: view.away,
        path_kind: view.path_kind.map(map_path_kind),
        rtt_ms: view.rtt_ms,
    }
}

fn map_client(view: RemoteClientStatusView) -> api::RemoteClientStatus {
    api::RemoteClientStatus {
        id: view.id,
        supported: view.supported,
        enabled: view.enabled,
        connected: view.connected,
    }
}

fn map_status(snap: RemoteStatusSnapshot) -> api::RemoteStatus {
    api::RemoteStatus {
        enabled: snap.enabled,
        running: snap.running,
        clients: snap.clients.into_iter().map(map_client).collect(),
        device_id: snap.device_id,
        fingerprint: snap.fingerprint,
        relays: snap.relays,
        direct_addrs: snap.direct_addrs,
        active_qr: snap.active_qr.map(map_qr),
        pending_pairing: snap.pending_pairing.map(map_pending),
        devices: snap.devices.into_iter().map(map_device).collect(),
        audit_log: snap
            .audit_log
            .into_iter()
            .map(|entry| api::RemoteAuditEntry {
                timestamp_ms: entry.timestamp_ms,
                device_name: entry.device_name,
                action: entry.action,
                summary: entry.summary,
            })
            .collect(),
        error: snap.error,
    }
}

// Account state and workspaces are returned only through the authenticated
// local management router. Prevent caching even during short polling.
pub(super) async fn web_status(
    State(service): State<ControlService>,
) -> ApiResult<impl axum::response::IntoResponse> {
    Ok((
        [(axum::http::header::CACHE_CONTROL, "no-store")],
        Json(service.remote().web_status().await?),
    ))
}
pub(super) async fn web_settings(
    State(service): State<ControlService>,
    ApiJson(input): ApiJson<api::WebSettingsInput>,
) -> ApiResult<StatusCode> {
    service
        .remote()
        .set_web_enabled(input.enabled, input.consent)
        .await?;
    Ok(StatusCode::NO_CONTENT)
}
pub(super) async fn web_login(
    State(service): State<ControlService>,
) -> ApiResult<impl axum::response::IntoResponse> {
    Ok((
        [(axum::http::header::CACHE_CONTROL, "no-store")],
        Json(api::WebLoginStart {
            url: service.remote().start_web_login().await?,
        }),
    ))
}
pub(super) async fn web_reset(
    State(service): State<ControlService>,
) -> ApiResult<impl axum::response::IntoResponse> {
    Ok((
        [(axum::http::header::CACHE_CONTROL, "no-store")],
        Json(api::WebLoginStart {
            url: service.remote().start_web_reset().await?,
        }),
    ))
}
pub(super) async fn web_cancel(State(service): State<ControlService>) -> ApiResult<StatusCode> {
    service.remote().cancel_web_login().await;
    Ok(StatusCode::NO_CONTENT)
}
pub(super) async fn web_bind(
    State(service): State<ControlService>,
    ApiJson(input): ApiJson<api::WebBindInput>,
) -> ApiResult<StatusCode> {
    service.remote().bind_web(input).await?;
    Ok(StatusCode::NO_CONTENT)
}
pub(super) async fn web_policy(
    State(service): State<ControlService>,
    ApiJson(input): ApiJson<api::WebPolicyInput>,
) -> ApiResult<StatusCode> {
    Ok(if service.remote().set_web_policy(input).await? {
        StatusCode::NO_CONTENT
    } else {
        StatusCode::CONFLICT
    })
}
pub(super) async fn web_unbind(State(service): State<ControlService>) -> ApiResult<StatusCode> {
    service.remote().unbind_web().await?;
    Ok(StatusCode::NO_CONTENT)
}
pub(super) async fn web_disconnect(
    State(service): State<ControlService>,
    ApiJson(input): ApiJson<api::WebConnectionInput>,
) -> ApiResult<StatusCode> {
    service.remote().disconnect_browser(Some(&input.id)).await;
    Ok(StatusCode::NO_CONTENT)
}
pub(super) async fn web_disconnect_all(
    State(service): State<ControlService>,
) -> ApiResult<StatusCode> {
    service.remote().disconnect_browser(None).await;
    Ok(StatusCode::NO_CONTENT)
}

pub(super) async fn web_decide(
    State(service): State<ControlService>,
    ApiJson(input): ApiJson<api::WebBrowserDecision>,
) -> ApiResult<StatusCode> {
    service.remote().decide_browser(input).await?;
    Ok(StatusCode::ACCEPTED)
}
pub(super) async fn web_revoke_grant(
    State(service): State<ControlService>,
    ApiJson(input): ApiJson<api::WebConnectionInput>,
) -> ApiResult<StatusCode> {
    service.remote().revoke_browser_grant(input.id).await?;
    Ok(StatusCode::ACCEPTED)
}
