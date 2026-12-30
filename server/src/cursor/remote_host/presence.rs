//! Serves `aiserver.v1.RemoteAgentHostPresenceService` locally when remote control is enabled.
use axum::{
    body::{Body, Bytes},
    extract::State,
    http::{header, HeaderName, HeaderValue, Request, Response},
    response::IntoResponse,
    routing::post,
    Router,
};
use prost::Message;

use crate::cursor::protocol::{
    proto::aiserver::v1::remote_presence::{
        Enrollment, Policy, RegistrationState, UserSettings, UserSettingsResponse,
        REGISTRATION_ENABLED,
    },
    routes::REMOTE_PRESENCE_PREFIX,
};

use super::rpc::RemoteHostRpc;

pub fn router(rpc: RemoteHostRpc) -> Router {
    let settings = UserSettingsResponse {
        settings: Some(UserSettings {
            automatic_registration_enabled: Some(true),
        }),
        policy: Some(Policy {
            enabled: Some(true),
            automatic_registration_enabled: Some(true),
            available: Some(true),
            automatic_registration_released: Some(true),
        }),
    }
    .encode_to_vec();

    // Reporting `has_enrollment_history = false` alongside `ENABLED` and a valid
    // `enrollment_generation` satisfies both initial auto-enrollment and reconnects.
    let registration = RegistrationState {
        state: REGISTRATION_ENABLED,
        enrollment_generation: Some(1),
        has_enrollment_history: Some(false),
    }
    .encode_to_vec();
    let enrollment = Enrollment {
        generation: 1,
        display_name: Some("CR BYOK".to_owned()),
    }
    .encode_to_vec();

    let mut router = Router::new();
    for (method, payload) in [
        ("GetRemoteControlV2UserSettings", settings.clone()),
        ("UpdateRemoteControlV2UserSettings", settings),
        ("GetSharedTargetRegistrationState", registration),
        ("EnableSharedTarget", enrollment),
        ("RevokeSharedTarget", Vec::new()),
        ("ListPendingControllerApprovals", Vec::new()),
        ("ListSharedTargets", Vec::new()),
        ("ListControllers", Vec::new()),
    ] {
        let bytes = Bytes::from(payload);
        let method_name = method;
        router = router.route(
            &format!("{REMOTE_PRESENCE_PREFIX}{method}"),
            post(move || unary_proto(method_name, bytes)),
        );
    }

    router
        .route(
            &format!("{REMOTE_PRESENCE_PREFIX}ConnectTarget"),
            post(connect_target),
        )
        .with_state(rpc)
}

async fn unary_proto(method: &'static str, payload: Bytes) -> Response<Body> {
    tracing::info!(
        method,
        "handled local Cursor RemoteAgentHostPresenceService unary RPC"
    );
    (
        [(
            header::CONTENT_TYPE,
            HeaderValue::from_static("application/proto"),
        )],
        payload,
    )
        .into_response()
}

async fn connect_target(
    State(rpc): State<RemoteHostRpc>,
    request: Request<Body>,
) -> Response<Body> {
    tracing::info!("accepted Cursor RemoteAgentHostPresenceService/ConnectTarget stream");
    let outgoing = rpc.accept(request.into_body().into_data_stream());
    let http_date = chrono::Utc::now()
        .format("%a, %d %b %Y %H:%M:%S GMT")
        .to_string();
    (
        [
            (header::CONTENT_TYPE, "application/connect+proto".to_owned()),
            (header::DATE, http_date),
            (
                HeaderName::from_static("connect-accept-encoding"),
                "gzip".to_owned(),
            ),
        ],
        Body::from_stream(outgoing),
    )
        .into_response()
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::http::StatusCode;
    use tower::ServiceExt;

    #[tokio::test]
    async fn registration_state_reports_enabled_without_history() {
        let request = Request::post(format!(
            "{REMOTE_PRESENCE_PREFIX}GetSharedTargetRegistrationState"
        ))
        .body(Body::empty())
        .unwrap();
        let response = router(RemoteHostRpc::default())
            .oneshot(request)
            .await
            .unwrap();
        assert_eq!(response.status(), StatusCode::OK);
        let body = axum::body::to_bytes(response.into_body(), 1024)
            .await
            .unwrap();
        let decoded = RegistrationState::decode(body.as_ref()).unwrap();
        assert_eq!(decoded.state, REGISTRATION_ENABLED);
        assert_eq!(decoded.has_enrollment_history, Some(false));
    }

    #[tokio::test]
    async fn user_settings_advertise_auto_registration_enabled() {
        let request = Request::post(format!(
            "{REMOTE_PRESENCE_PREFIX}GetRemoteControlV2UserSettings"
        ))
        .body(Body::empty())
        .unwrap();
        let response = router(RemoteHostRpc::default())
            .oneshot(request)
            .await
            .unwrap();
        assert_eq!(response.status(), StatusCode::OK);
        let body = axum::body::to_bytes(response.into_body(), 1024)
            .await
            .unwrap();
        let decoded = UserSettingsResponse::decode(body.as_ref()).unwrap();
        assert_eq!(
            decoded
                .settings
                .and_then(|s| s.automatic_registration_enabled),
            Some(true)
        );
        assert_eq!(decoded.policy.and_then(|p| p.enabled), Some(true));
    }
}
