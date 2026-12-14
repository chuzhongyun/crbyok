//! Remote About page configuration fetcher, validator, and disk cache.

use std::{
    path::{Path as FilePath, PathBuf},
    time::Duration,
};

use axum::http::HeaderMap;
use control_api::{AboutConfigResponse, AboutConfigSource, AboutLicenseInfo, AboutRemoteContent};
use url::Url;
use uuid::Uuid;

use crate::{config, Error, Result};

const LANGUAGE_HEADER: &str = "accept-language";
const FETCH_TIMEOUT: Duration = Duration::from_secs(8);
const MAX_HIGHLIGHTS: usize = 10;
const MAX_LINKS: usize = 20;

pub(super) fn about_endpoint(language: &str) -> &'static str {
    match language {
        "zh-CN" => "https://crbyok.cznova.com/config/about/zh-CN.json",
        _ => "https://crbyok.cznova.com/config/about/en-US.json",
    }
}

pub(super) fn about_language(headers: &HeaderMap) -> &'static str {
    match headers
        .get(LANGUAGE_HEADER)
        .and_then(|value| value.to_str().ok())
    {
        Some(value) if value.trim().eq_ignore_ascii_case("zh-CN") => "zh-CN",
        _ => "en-US",
    }
}

pub(super) fn about_cache_path(language: &str) -> Result<PathBuf> {
    let locale = if language == "zh-CN" {
        "zh-CN"
    } else {
        "en-US"
    };
    Ok(config::cache_dir()?
        .join("about")
        .join(format!("{locale}.json")))
}

pub(super) fn validate_about_content(
    mut content: AboutRemoteContent,
) -> Result<AboutRemoteContent> {
    if content.schema_version != 1 {
        return Err(Error::Provider(format!(
            "unsupported about config schemaVersion: {}",
            content.schema_version
        )));
    }
    if content.highlights.len() > MAX_HIGHLIGHTS {
        return Err(Error::Provider(format!(
            "about config highlights exceed limit ({MAX_HIGHLIGHTS})"
        )));
    }
    if content.links.len() > MAX_LINKS {
        return Err(Error::Provider(format!(
            "about config links exceed limit ({MAX_LINKS})"
        )));
    }

    content.updated_at = content
        .updated_at
        .map(|value| value.trim().to_string())
        .filter(|value| !value.is_empty());
    content.headline = content.headline.trim().to_string();
    content.tagline = content.tagline.trim().to_string();

    for highlight in &mut content.highlights {
        highlight.label = highlight.label.trim().to_string();
        highlight.value = highlight.value.trim().to_string();
        if highlight.label.is_empty() || highlight.value.is_empty() {
            return Err(Error::Provider(
                "about config highlight label and value must not be empty".into(),
            ));
        }
    }

    for link in &mut content.links {
        link.id = link.id.trim().to_string();
        link.title = link.title.trim().to_string();
        link.description = link.description.trim().to_string();
        link.action_label = link.action_label.trim().to_string();
        link.url = link.url.trim().to_string();
        if link.id.is_empty() || link.title.is_empty() || link.action_label.is_empty() {
            return Err(Error::Provider(
                "about config link id, title, and actionLabel must not be empty".into(),
            ));
        }
        validate_http_url(&link.url)?;
    }

    content.license = content.license.and_then(normalize_license);

    Ok(content)
}

fn normalize_license(mut license: AboutLicenseInfo) -> Option<AboutLicenseInfo> {
    license.name = license.name.trim().to_string();
    license.summary = license.summary.trim().to_string();
    license.attribution = license.attribution.trim().to_string();
    license.disclaimer = license.disclaimer.trim().to_string();
    if license.name.is_empty()
        && license.summary.is_empty()
        && license.attribution.is_empty()
        && license.disclaimer.is_empty()
    {
        None
    } else {
        Some(license)
    }
}

fn validate_http_url(raw: &str) -> Result<()> {
    let parsed = Url::parse(raw)
        .map_err(|error| Error::Provider(format!("about config link URL is invalid: {error}")))?;
    if !matches!(parsed.scheme(), "http" | "https") || parsed.host_str().is_none() {
        return Err(Error::Provider(
            "about config link URL must be an absolute HTTP or HTTPS URL".into(),
        ));
    }
    Ok(())
}

async fn write_about_cache(path: &FilePath, content: &AboutRemoteContent) -> Result<()> {
    if let Some(parent) = path.parent() {
        tokio::fs::create_dir_all(parent).await?;
    }
    let bytes = serde_json::to_vec(content)?;
    let file_name = path
        .file_name()
        .and_then(|name| name.to_str())
        .unwrap_or("about.json");
    let temporary = path.with_file_name(format!(".{file_name}.{}.tmp", Uuid::new_v4()));
    tokio::fs::write(&temporary, bytes).await?;
    if let Err(error) = tokio::fs::rename(&temporary, path).await {
        let _ = tokio::fs::remove_file(&temporary).await;
        return Err(error.into());
    }
    Ok(())
}

async fn read_about_cache(path: &FilePath) -> Result<AboutRemoteContent> {
    let bytes = tokio::fs::read(path).await?;
    let parsed = serde_json::from_slice::<AboutRemoteContent>(&bytes)?;
    validate_about_content(parsed)
}

pub(super) async fn fetch_with_cache(
    client: &reqwest::Client,
    endpoint: &str,
    cache_path: Option<&FilePath>,
) -> Option<AboutConfigResponse> {
    let fetched: Result<AboutRemoteContent> = async {
        let response = client.get(endpoint).timeout(FETCH_TIMEOUT).send().await?;
        let status = response.status();
        if !status.is_success() {
            let body = response.text().await.unwrap_or_default();
            return Err(Error::Provider(format!(
                "about config JSON request failed ({status}): {}",
                body.chars().take(200).collect::<String>()
            )));
        }
        let payload = response.json::<AboutRemoteContent>().await?;
        validate_about_content(payload)
    }
    .await;

    match fetched {
        Ok(content) => {
            if let Some(path) = cache_path {
                if let Err(error) = write_about_cache(path, &content).await {
                    tracing::warn!(%error, path = %path.display(), "failed to update about config cache");
                }
            }
            Some(AboutConfigResponse {
                source: AboutConfigSource::Remote,
                content,
            })
        }
        Err(fetch_error) => {
            tracing::warn!(%fetch_error, endpoint, "about config JSON request failed; trying disk cache");
            let path = cache_path?;
            match read_about_cache(path).await {
                Ok(content) => Some(AboutConfigResponse {
                    source: AboutConfigSource::Cache,
                    content,
                }),
                Err(cache_error) => {
                    tracing::debug!(%cache_error, path = %path.display(), "no valid cached about config available");
                    None
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use axum::{routing::get, Json, Router};
    use tokio::net::TcpListener;

    use super::*;

    fn sample_zh_payload() -> serde_json::Value {
        serde_json::json!({
            "schemaVersion": 1,
            "updatedAt": "2026-12-14",
            "headline": "CR BYOK",
            "tagline": "本机多客户端模型网关与桌面工作台",
            "links": [
                {
                    "id": "website",
                    "title": "官方网站",
                    "description": "https://crbyok.cznova.com/",
                    "actionLabel": "访问官网",
                    "url": "https://crbyok.cznova.com/"
                },
                {
                    "id": "github",
                    "title": "GitHub",
                    "description": "https://github.com/chuzhongyun/crbyok",
                    "actionLabel": "打开仓库",
                    "url": "https://github.com/chuzhongyun/crbyok"
                },
                {
                    "id": "qq-group",
                    "title": "QQ 交流群",
                    "description": "1129453441",
                    "actionLabel": "加入 Q 群",
                    "url": "https://qm.qq.com/q/iUWS4FLR2U"
                }
            ]
        })
    }

    #[test]
    fn validates_well_formed_about_payload() {
        let parsed: AboutRemoteContent =
            serde_json::from_value(sample_zh_payload()).expect("fixture JSON parses");
        let validated = validate_about_content(parsed).expect("fixture validates");
        assert_eq!(validated.schema_version, 1);
        assert_eq!(validated.links.len(), 3);
    }

    #[test]
    fn rejects_invalid_schema_version_and_unsafe_urls() {
        let bad_schema: AboutRemoteContent = serde_json::from_value(serde_json::json!({
            "schemaVersion": 2,
            "links": []
        }))
        .unwrap();
        assert!(validate_about_content(bad_schema).is_err());

        for bad_url in [
            "javascript:alert(1)",
            "file:///etc/passwd",
            "data:text/html,hi",
            "/relative/path",
        ] {
            let payload: AboutRemoteContent = serde_json::from_value(serde_json::json!({
                "schemaVersion": 1,
                "links": [{
                    "id": "bad",
                    "title": "Bad",
                    "actionLabel": "Open",
                    "url": bad_url
                }]
            }))
            .unwrap();
            assert!(validate_about_content(payload).is_err(), "{bad_url}");
        }
    }

    #[tokio::test]
    async fn fetches_remote_writes_cache_and_falls_back_when_offline() {
        let payload = sample_zh_payload();
        let app = Router::new().route(
            "/about.json",
            get(move || {
                let body = payload.clone();
                async move { Json(body) }
            }),
        );
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let server = tokio::spawn(async move {
            let _ = axum::serve(listener, app).await;
        });

        let dir = tempfile::tempdir().unwrap();
        let cache_path = dir.path().join("about").join("zh-CN.json");
        let client = reqwest::Client::new();
        let url = format!("http://{addr}/about.json");

        // 1. Online fetch -> Remote + writes disk cache
        let online = fetch_with_cache(&client, &url, Some(&cache_path))
            .await
            .expect("online response");
        assert_eq!(online.source, AboutConfigSource::Remote);
        assert_eq!(online.content.headline, "CR BYOK");
        assert!(cache_path.exists());

        // 2. Shut down server -> falls back to disk cache
        server.abort();
        let offline = fetch_with_cache(&client, "http://127.0.0.1:1/about.json", Some(&cache_path))
            .await
            .expect("cached response");
        assert_eq!(offline.source, AboutConfigSource::Cache);
        assert_eq!(offline.content.links.len(), 3);

        // 3. Offline without cache -> None
        let missing_cache = dir.path().join("about").join("missing.json");
        let none = fetch_with_cache(
            &client,
            "http://127.0.0.1:1/about.json",
            Some(&missing_cache),
        )
        .await;
        assert!(none.is_none());
    }
}
