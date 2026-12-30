//! The only outbound boundary for diagnostics.
use super::preview::Package;
use crate::storage::Store;
use reqwest::{
    multipart::{Form, Part},
    StatusCode,
};
use std::time::Duration;

const ENDPOINT: &str = "https://crbyok.cznova.com/api/v1/diagnostics";

#[derive(Debug, Clone, Copy)]
pub(crate) struct Failure(pub u16, pub &'static str, pub Option<u64>);
impl Failure {
    pub(super) const LOCAL: Self = Self(500, "local_unavailable", None);
    pub(super) const UNKNOWN: Self = Self(502, "receipt_unknown", None);
    pub(super) const INVALID: Self = Self(400, "invalid_input", None);
    pub(super) const BUSY: Self = Self(409, "busy", None);
    pub(super) const EXPIRED: Self = Self(410, "expired", None);
}

pub(super) fn destination() -> Result<url::Url, Failure> {
    #[cfg(debug_assertions)]
    if let Some(value) = std::env::var_os("CRBYOK_DIAGNOSTICS_URL") {
        let url = url::Url::parse(&value.to_string_lossy()).map_err(|_| Failure::LOCAL)?;
        if !matches!(url.scheme(), "http" | "https")
            || !loopback(&url)
            || url.port().is_none()
            || !url.username().is_empty()
            || url.password().is_some()
            || url.query().is_some()
            || url.fragment().is_some()
        {
            return Err(Failure::LOCAL);
        }
        return Ok(url);
    }
    Ok(url::Url::parse(ENDPOINT).expect("static endpoint"))
}
fn loopback(url: &url::Url) -> bool {
    matches!(url.host(),Some(url::Host::Ipv4(ip)) if ip.is_loopback())
        || matches!(url.host(),Some(url::Host::Ipv6(ip)) if ip.is_loopback())
}
pub(super) fn valid_code(id: &str) -> bool {
    id.len() == 8
        && id
            .bytes()
            .all(|b| b"23456789ABCDEFGHJKLMNPQRSTUVWXYZ".contains(&b))
}

pub(super) async fn send(store: &Store, package: &Package) -> Result<String, Failure> {
    let builder = if loopback(&package.destination) {
        reqwest::Client::builder().no_proxy()
    } else {
        crate::network::client_builder(store)
            .await
            .map_err(|_| Failure::LOCAL)?
            .https_only(true)
    };
    let client = builder
        .redirect(reqwest::redirect::Policy::none())
        .retry(reqwest::retry::never())
        .connect_timeout(Duration::from_secs(15))
        .timeout(Duration::from_secs(120))
        .build()
        .map_err(|_| Failure::LOCAL)?;
    let file = Part::bytes(package.archive.zip.clone())
        .file_name("crbyok-diagnostics.zip")
        .mime_str("application/zip")
        .map_err(|_| Failure::LOCAL)?;
    let mut response = client
        .post(package.destination.clone())
        .multipart(
            Form::new()
                .text("meta", package.meta.clone())
                .part("logs", file),
        )
        .send()
        .await
        .map_err(|e| {
            if e.is_timeout() {
                Failure(504, "receipt_unknown", None)
            } else {
                Failure::UNKNOWN
            }
        })?;
    let retry = response
        .headers()
        .get("retry-after")
        .and_then(|v| v.to_str().ok())
        .and_then(|v| v.parse::<u64>().ok())
        .filter(|s| *s <= 86400);
    match response.status() {
        StatusCode::OK => {}
        StatusCode::TOO_MANY_REQUESTS => return Err(Failure(429, "rate_limited", retry)),
        StatusCode::SERVICE_UNAVAILABLE => return Err(Failure(503, "unavailable", retry)),
        StatusCode::PAYLOAD_TOO_LARGE => return Err(Failure(413, "too_large", None)),
        StatusCode::CONFLICT => return Err(Failure(409, "conflict", None)),
        s if s.is_client_error() || s.is_redirection() => {
            return Err(Failure(502, "rejected", None))
        }
        _ => return Err(Failure::UNKNOWN),
    }
    let mut bytes = Vec::new();
    while let Some(chunk) = response.chunk().await.map_err(|_| Failure::UNKNOWN)? {
        if bytes.len() + chunk.len() > 4096 {
            return Err(Failure::UNKNOWN);
        }
        bytes.extend_from_slice(&chunk);
    }
    #[derive(serde::Deserialize)]
    #[serde(deny_unknown_fields)]
    struct Receipt {
        id: String,
    }
    serde_json::from_slice::<Receipt>(&bytes)
        .ok()
        .map(|r| r.id)
        .filter(|id| valid_code(id))
        .ok_or(Failure::UNKNOWN)
}
