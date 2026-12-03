//! Implements advertisement configuration endpoints.
//! Advertisement service contract and desktop HTTP handler.

use std::{
    collections::{BTreeSet, HashMap},
    path::{Path as FilePath, PathBuf},
};

use axum::{
    body::Body,
    extract::{Path, State},
    http::{header, HeaderMap, HeaderValue, Response, StatusCode},
    Json,
};
use bytes::BytesMut;
use futures_util::StreamExt;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use url::Url;
use uuid::Uuid;

use crate::{config, Error, Result};

use super::ControlService;

// 此广告拉取不涉及用户隐私，用户id随机产生
// 开源项目广告为作者唯一收入来源，PR时请勿去除此广告

pub(super) const ADS_ENDPOINTS: [&str; 2] = [
    "https://ads.cznova.com/api/v1/ads?placement=menu",
    "https://crbyok-ads.caped-bulky-8o.workers.dev/api/v1/ads?placement=menu",
];
pub(super) const DEVICE_ID_HEADER: &str = "X-Cursor-Assistant-Device-ID";
pub(super) const OS_HEADER: &str = "X-Cursor-Assistant-OS";
pub(super) const APP_VERSION_HEADER: &str = "X-Cursor-Assistant-Version";
pub(super) const DISABLED_AD_IDS_HEADER: &str = "disable-ad-ids";
pub(super) const LANGUAGE_HEADER: &str = "accept-language";
const ADS_IMAGE_ROUTE: &str = "/__byok-api__/api/v2/promotions/images";
const MAX_AD_IMAGE_BYTES: usize = 10 * 1024 * 1024;
const IMAGE_EXTENSIONS: &[&str] = &["png", "jpg", "gif", "webp", "avif"];

#[derive(Clone, Debug, Deserialize, Serialize)]
pub struct AdRuntime {
    pub slots: Vec<AdSlot>,
}

#[derive(Clone, Copy, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum AdKind {
    #[default]
    Promotion,
    Announcement,
}

fn default_dismissible() -> bool {
    true
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AdSlot {
    pub id: String,
    #[serde(default)]
    pub kind: AdKind,
    pub enabled: bool,
    pub placement: AdPlacement,
    #[serde(default)]
    pub priority: i32,
    #[serde(default = "default_dismissible")]
    pub dismissible: bool,
    pub target: AdTarget,
    pub content: AdContent,
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum AdPlacement {
    Menu,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AdTarget {
    pub title: String,
    #[serde(default)]
    pub description: String,
    #[serde(default)]
    pub image_url: String,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AdContent {
    pub title: String,
    #[serde(default)]
    pub description: String,
    #[serde(default)]
    pub image_url: String,
    #[serde(default)]
    pub details: Vec<AdDetail>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub button: Option<AdButton>,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
pub struct AdDetail {
    pub label: String,
    pub value: String,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
pub struct AdButton {
    pub label: String,
    pub action: AdAction,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
pub struct AdAction {
    #[serde(rename = "type")]
    pub action_type: AdActionType,
    pub url: String,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
pub struct AdDismissalInput {
    pub reason: String,
}

#[derive(Clone, Copy, Debug, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum AdActionType {
    OpenBrowser,
}

impl AdRuntime {
    pub(super) fn into_menu_slots(mut self) -> Result<Self> {
        self.slots
            .retain(|slot| slot.enabled && slot.placement == AdPlacement::Menu);
        self.slots
            .sort_by_key(|slot| std::cmp::Reverse(slot.priority));
        for slot in &mut self.slots {
            slot.target.image_url = slot.target.image_url.trim().to_owned();
            slot.content.image_url = slot.content.image_url.trim().to_owned();
            if !slot.target.image_url.is_empty() {
                validate_http_url(&slot.target.image_url, "target.imageUrl")?;
            }
            if !slot.content.image_url.is_empty() {
                validate_http_url(&slot.content.image_url, "content.imageUrl")?;
            }
            if let Some(button) = &slot.content.button {
                validate_http_url(&button.action.url, "content.button.action.url")?;
            }
        }
        Ok(self)
    }

    pub(super) async fn cache_images(&mut self, client: &reqwest::Client) {
        let urls = self
            .slots
            .iter()
            .flat_map(|slot| [&slot.target.image_url, &slot.content.image_url])
            .filter(|url| !url.is_empty())
            .cloned()
            .collect::<BTreeSet<_>>();
        if urls.is_empty() {
            return;
        }
        let cache_dir = match ad_cache_dir() {
            Ok(path) => path,
            Err(error) => {
                tracing::warn!(%error, "failed to resolve advertisement image cache directory");
                return;
            }
        };
        let downloads = futures_util::future::join_all(urls.iter().map(|url| {
            let cache_dir = &cache_dir;
            async move {
                let result = cache_image(client, cache_dir, url).await;
                (url, result)
            }
        }))
        .await;
        let mut cached_urls = HashMap::new();
        for (url, result) in downloads {
            match result {
                Ok(cached_url) => {
                    cached_urls.insert(url.as_str(), cached_url);
                }
                Err(error) => {
                    tracing::warn!(%error, image_url = %url, "failed to cache advertisement image")
                }
            }
        }
        for slot in &mut self.slots {
            if let Some(url) = cached_urls.get(slot.target.image_url.as_str()) {
                slot.target.image_url.clone_from(url);
            }
            if let Some(url) = cached_urls.get(slot.content.image_url.as_str()) {
                slot.content.image_url.clone_from(url);
            }
        }
    }
}

/// Advertisement images are derived data: they live inside the storage root so
/// the quota accounts for them and the retention sweep can reclaim them.
fn ad_cache_dir() -> Result<PathBuf> {
    Ok(config::cache_dir()?.join("ads"))
}

async fn cache_image(client: &reqwest::Client, cache_dir: &FilePath, url: &str) -> Result<String> {
    tokio::fs::create_dir_all(cache_dir).await?;
    let hash = hex::encode(Sha256::digest(url.as_bytes()));
    if let Some(file_name) = cached_file_name(cache_dir, &hash).await {
        return Ok(format!("{ADS_IMAGE_ROUTE}/{file_name}"));
    }

    let response = client
        .get(url)
        .timeout(std::time::Duration::from_secs(10))
        .send()
        .await?;
    if !response.status().is_success() {
        return Err(Error::Provider(format!(
            "advertisement image download failed ({})",
            response.status()
        )));
    }
    let content_type = response
        .headers()
        .get(header::CONTENT_TYPE)
        .and_then(|value| value.to_str().ok())
        .and_then(image_extension)
        .ok_or_else(|| {
            Error::Provider("advertisement image has an unsupported content type".into())
        })?;
    if response
        .content_length()
        .is_some_and(|length| length > MAX_AD_IMAGE_BYTES as u64)
    {
        return Err(Error::Provider("advertisement image exceeds 10 MiB".into()));
    }

    let mut bytes = BytesMut::new();
    let mut stream = response.bytes_stream();
    while let Some(chunk) = stream.next().await {
        let chunk = chunk?;
        if bytes.len() + chunk.len() > MAX_AD_IMAGE_BYTES {
            return Err(Error::Provider("advertisement image exceeds 10 MiB".into()));
        }
        bytes.extend_from_slice(&chunk);
    }

    let file_name = format!("{hash}.{content_type}");
    let destination = cache_dir.join(&file_name);
    let temporary = cache_dir.join(format!(".{file_name}.{}.tmp", Uuid::new_v4()));
    tokio::fs::write(&temporary, &bytes).await?;
    if let Err(error) = tokio::fs::rename(&temporary, &destination).await {
        if !destination.exists() {
            let _ = tokio::fs::remove_file(&temporary).await;
            return Err(error.into());
        }
        let _ = tokio::fs::remove_file(&temporary).await;
    }
    Ok(format!("{ADS_IMAGE_ROUTE}/{file_name}"))
}

async fn cached_file_name(cache_dir: &FilePath, hash: &str) -> Option<String> {
    for extension in IMAGE_EXTENSIONS {
        let file_name = format!("{hash}.{extension}");
        if tokio::fs::metadata(cache_dir.join(&file_name))
            .await
            .is_ok()
        {
            return Some(file_name);
        }
    }
    None
}

fn image_extension(content_type: &str) -> Option<&'static str> {
    match content_type
        .split(';')
        .next()
        .unwrap_or_default()
        .trim()
        .to_ascii_lowercase()
        .as_str()
    {
        "image/png" => Some("png"),
        "image/jpeg" => Some("jpg"),
        "image/gif" => Some("gif"),
        "image/webp" => Some("webp"),
        "image/avif" => Some("avif"),
        _ => None,
    }
}

fn validate_http_url(value: &str, field: &str) -> Result<()> {
    let url = Url::parse(value)
        .map_err(|error| Error::Provider(format!("advertisement {field} is invalid: {error}")))?;
    if !matches!(url.scheme(), "http" | "https") || url.host_str().is_none() {
        return Err(Error::Provider(format!(
            "advertisement {field} must be an absolute HTTP or HTTPS URL"
        )));
    }
    Ok(())
}

pub async fn image(
    Path(file_name): Path<String>,
) -> std::result::Result<Response<Body>, StatusCode> {
    let (hash, extension) = file_name.rsplit_once('.').ok_or(StatusCode::NOT_FOUND)?;
    if hash.len() != 64
        || !hash.bytes().all(|byte| byte.is_ascii_hexdigit())
        || !IMAGE_EXTENSIONS.contains(&extension)
    {
        return Err(StatusCode::NOT_FOUND);
    }
    let path: PathBuf = ad_cache_dir()
        .map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?
        .join(&file_name);
    let bytes = tokio::fs::read(path).await.map_err(|error| {
        if error.kind() == std::io::ErrorKind::NotFound {
            StatusCode::NOT_FOUND
        } else {
            StatusCode::INTERNAL_SERVER_ERROR
        }
    })?;
    let mut response = Response::new(Body::from(bytes));
    response.headers_mut().insert(
        header::CONTENT_TYPE,
        HeaderValue::from_static(content_type_for_extension(extension)),
    );
    response.headers_mut().insert(
        header::CACHE_CONTROL,
        HeaderValue::from_static("public, max-age=31536000, immutable"),
    );
    response.headers_mut().insert(
        header::X_CONTENT_TYPE_OPTIONS,
        HeaderValue::from_static("nosniff"),
    );
    Ok(response)
}

fn content_type_for_extension(extension: &str) -> &'static str {
    match extension {
        "png" => "image/png",
        "jpg" => "image/jpeg",
        "gif" => "image/gif",
        "webp" => "image/webp",
        "avif" => "image/avif",
        _ => "application/octet-stream",
    }
}

pub async fn get(
    State(service): State<ControlService>,
    headers: HeaderMap,
) -> Result<Json<AdRuntime>> {
    let disabled_ad_ids = headers
        .get(DISABLED_AD_IDS_HEADER)
        .and_then(|value| value.to_str().ok());
    Ok(Json(
        service.ads(disabled_ad_ids, ad_language(&headers)).await?,
    ))
}

fn ad_language(headers: &HeaderMap) -> &'static str {
    match headers
        .get(LANGUAGE_HEADER)
        .and_then(|value| value.to_str().ok())
    {
        Some(value) if value.eq_ignore_ascii_case("zh-CN") => "zh-CN",
        _ => "en-US",
    }
}

#[cfg(test)]
mod tests {
    use std::sync::{
        atomic::{AtomicUsize, Ordering},
        Arc,
    };

    use axum::{
        body::Body,
        http::{header, Response},
        routing::get,
        Router,
    };

    use super::*;

    #[test]
    fn allows_pure_text_ad_slots_without_images_or_button() {
        let runtime: AdRuntime = serde_json::from_value(serde_json::json!({
            "slots": [
                {
                    "id": "low-promo",
                    "kind": "promotion",
                    "priority": 10,
                    "enabled": true,
                    "placement": "menu",
                    "target": {
                        "title": "低优先级推广",
                        "description": "排在后面"
                    },
                    "content": {
                        "title": "推广",
                        "description": "推广说明"
                    }
                },
                {
                    "id": "text-notice",
                    "kind": "announcement",
                    "priority": 100,
                    "dismissible": false,
                    "enabled": true,
                    "placement": "menu",
                    "target": {
                        "title": "纯文字公告",
                        "description": "无需配置图片"
                    },
                    "content": {
                        "title": "公告详情",
                        "description": "这是一条纯文字公告内容。"
                    }
                }
            ]
        }))
        .unwrap();

        let validated = runtime.into_menu_slots().unwrap();
        assert_eq!(validated.slots.len(), 2);
        assert_eq!(validated.slots[0].id, "text-notice");
        assert_eq!(validated.slots[0].kind, AdKind::Announcement);
        assert_eq!(validated.slots[0].priority, 100);
        assert!(!validated.slots[0].dismissible);
        assert_eq!(validated.slots[1].id, "low-promo");
        assert!(validated.slots[1].dismissible);
        assert!(validated.slots[0].target.image_url.is_empty());
        assert!(validated.slots[0].content.image_url.is_empty());
        assert!(validated.slots[0].content.details.is_empty());
        assert!(validated.slots[0].content.button.is_none());
    }

    #[test]
    fn recognizes_supported_image_content_types() {
        assert_eq!(image_extension("image/png"), Some("png"));
        assert_eq!(image_extension("image/jpeg; charset=binary"), Some("jpg"));
        assert_eq!(image_extension("IMAGE/WEBP"), Some("webp"));
        assert_eq!(image_extension("image/svg+xml"), None);
        assert_eq!(image_extension("text/html"), None);
    }

    #[tokio::test]
    async fn downloads_an_ad_image_once_and_reuses_the_cache() {
        let requests = Arc::new(AtomicUsize::new(0));
        let request_counter = requests.clone();
        let app = Router::new().route(
            "/ad.png",
            get(move || {
                request_counter.fetch_add(1, Ordering::SeqCst);
                async {
                    Response::builder()
                        .header(header::CONTENT_TYPE, "image/png")
                        .body(Body::from(&b"cached image"[..]))
                        .unwrap()
                }
            }),
        );
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address = listener.local_addr().unwrap();
        let server = tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
        let root = tempfile::tempdir().unwrap();
        let client = reqwest::Client::new();
        let remote_url = format!("http://{address}/ad.png");

        let first = cache_image(&client, root.path(), &remote_url)
            .await
            .unwrap();
        let second = cache_image(&client, root.path(), &remote_url)
            .await
            .unwrap();

        assert_eq!(first, second);
        assert!(first.starts_with(ADS_IMAGE_ROUTE));
        assert_eq!(requests.load(Ordering::SeqCst), 1);
        let file_name = first.rsplit('/').next().unwrap();
        assert_eq!(
            tokio::fs::read(root.path().join(file_name)).await.unwrap(),
            b"cached image"
        );
        server.abort();
    }
}
