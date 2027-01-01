//! Keeps Cursor Agent traffic on the endpoint selected with `agent -e`.
use axum::{
    body::Body,
    http::{header, HeaderValue, Response, StatusCode},
};
use prost::Message;

use crate::Result;

const HTTP2_CONFIG_FORCE_ALL_DISABLED: i32 = 1;

#[derive(Clone, PartialEq, Message)]
struct ServerConfigResponse {
    #[prost(string, tag = "6")]
    config_version: String,
    #[prost(int32, tag = "7")]
    http2_config: i32,
    #[prost(bool, optional, tag = "28")]
    cli_sandbox_default_enabled: Option<bool>,
}

pub async fn get(
    axum::extract::State(registry): axum::extract::State<crate::cursor::TransportRegistry>,
    headers: axum::http::HeaderMap,
) -> Result<Response<Body>> {
    // Direct CLI requests have no MITM entry point. Keep them on their selected endpoint.
    let proxied = headers.contains_key(crate::api::cursor::proxy::UPSTREAM_URL_HEADER);
    if proxied
        && crate::local_app::needs_http1(
            headers
                .get("x-cursor-client-version")
                .and_then(|v| v.to_str().ok()),
        )
    {
        registry.request_http1("legacy_client");
    }
    let native =
        proxied && !registry.http1_fallback() && registry.store().cursor_http2_preferred().await?;
    if proxied {
        registry.diagnostics.record(
            None,
            crate::cursor::diagnostics::Observation::Negotiation { http2: native },
        );
    }
    let payload = server_config(native).encode_to_vec();
    let mut response = Response::new(Body::from(payload));
    *response.status_mut() = StatusCode::OK;
    response.headers_mut().insert(
        header::CONTENT_TYPE,
        HeaderValue::from_static("application/proto"),
    );
    Ok(response)
}

fn server_config(native: bool) -> ServerConfigResponse {
    ServerConfigResponse {
        config_version: if native {
            "crbyok_agent_h2_v1"
        } else {
            "crbyok_local_agent_v1"
        }
        .into(),
        http2_config: if native {
            0
        } else {
            HTTP2_CONFIG_FORCE_ALL_DISABLED
        },
        cli_sandbox_default_enabled: Some(true),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn forces_agent_cli_to_use_the_selected_legacy_endpoint() {
        assert_eq!(server_config(true).http2_config, 0);
        let config = server_config(false);
        assert_eq!(config.http2_config, HTTP2_CONFIG_FORCE_ALL_DISABLED);
        assert_eq!(config.cli_sandbox_default_enabled, Some(true));
    }
}
