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

pub(super) fn announcement_endpoint(language: &str) -> &'static str {
    match language {
        "zh-CN" => "https://crbyok.cznova.com/config/announcements/zh-CN.json",
        _ => "https://crbyok.cznova.com/config/announcements/en-US.json",
    }
}
pub(super) const ADS_ENDPOINTS: [&str; 2] = [
    "https://ads.cznova.com/api/v1/ads?placement=menu&v=2",
    "https://crbyok-ads.caped-bulky-8o.workers.dev/api/v1/ads?placement=menu&v=2",
];
pub(super) const DEVICE_ID_HEADER: &str = "X-Cursor-Assistant-Device-ID";
pub(super) const OS_HEADER: &str = "X-Cursor-Assistant-OS";
pub(super) const APP_VERSION_HEADER: &str = "X-Cursor-Assistant-Version";
pub(super) const DISABLED_AD_IDS_HEADER: &str = "disable-ad-ids";
pub(super) const LANGUAGE_HEADER: &str = "accept-language";
const ADS_IMAGE_ROUTE: &str = "/__byok-api__/api/v2/promotions/images";
const MAX_AD_IMAGE_BYTES: usize = 10 * 1024 * 1024;
const IMAGE_EXTENSIONS: &[&str] = &["png", "jpg", "gif", "webp", "avif"];

#[derive(Clone, Debug, Default, Deserialize, Serialize)]
pub struct AdRuntime {
    pub announcements: Vec<AnnouncementSlot>,
    pub promotions: Vec<AdSlot>,
}

#[derive(Clone, Debug, Default, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct AnnouncementsPayload {
    pub schema_version: u32,
    pub items: Vec<AnnouncementSlot>,
}

#[derive(Clone, Debug, Default, Deserialize)]
pub(super) struct PromotionsPayload {
    #[serde(default)]
    pub slots: Vec<AdSlot>,
}

#[derive(Clone, Copy, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum AnnouncementDisplay {
    #[default]
    Card,
    Modal,
}

fn default_dismissible() -> bool {
    true
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AnnouncementSlot {
    pub id: String,
    pub version: String,
    pub enabled: bool,
    #[serde(default)]
    pub display: AnnouncementDisplay,
    #[serde(default)]
    pub keep_in_sidebar: bool,
    #[serde(default)]
    pub priority: i32,
    #[serde(default = "default_dismissible")]
    pub dismissible: bool,
    #[serde(default)]
    pub target: AdTarget,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub starts_at: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub expires_at: Option<String>,
    pub content: AdContent,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AdSlot {
    pub id: String,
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

#[derive(Clone, Debug, Default, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AdTarget {
    #[serde(default)]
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
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub buttons: Vec<AdButton>,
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

fn validate_slot_media(target: &mut AdTarget, content: &mut AdContent) -> Result<()> {
    target.image_url = target.image_url.trim().to_owned();
    content.image_url = content.image_url.trim().to_owned();
    if !target.image_url.is_empty() {
        validate_http_url(&target.image_url, "target.imageUrl")?;
    }
    if !content.image_url.is_empty() {
        validate_http_url(&content.image_url, "content.imageUrl")?;
    }
    for button in &content.buttons {
        validate_http_url(&button.action.url, "content.buttons[].action.url")?;
    }
    Ok(())
}

impl AnnouncementsPayload {
    pub(super) fn validate(mut self) -> Result<Self> {
        if self.schema_version != 1 {
            return Err(Error::Provider(format!(
                "unsupported announcement schema version: {}",
                self.schema_version
            )));
        }
        self.items.retain(|item| item.enabled);
        self.items
            .sort_by_key(|item| std::cmp::Reverse(item.priority));
        for item in &mut self.items {
            item.version = item.version.trim().to_owned();
            if item.version.is_empty() {
                return Err(Error::Provider(format!(
                    "announcement {} has an empty version",
                    item.id
                )));
            }
            let starts_at = item
                .starts_at
                .as_deref()
                .map(parse_announcement_timestamp)
                .transpose()?;
            let expires_at = item
                .expires_at
                .as_deref()
                .map(parse_announcement_timestamp)
                .transpose()?;
            if matches!((starts_at, expires_at), (Some(start), Some(end)) if start >= end) {
                return Err(Error::Provider(format!(
                    "announcement {} has an invalid validity window",
                    item.id
                )));
            }
            if item.target.title.trim().is_empty() {
                item.target.title = item.content.title.clone();
                if item.target.description.trim().is_empty() {
                    item.target.description = item.content.description.clone();
                }
            }
            validate_slot_media(&mut item.target, &mut item.content)?;
        }
        Ok(self)
    }

    pub(super) fn into_active_items(
        self,
        now: chrono::DateTime<chrono::Utc>,
    ) -> Vec<AnnouncementSlot> {
        self.items
            .into_iter()
            .filter(|item| {
                let starts_at = item
                    .starts_at
                    .as_deref()
                    .and_then(|value| parse_announcement_timestamp(value).ok());
                let expires_at = item
                    .expires_at
                    .as_deref()
                    .and_then(|value| parse_announcement_timestamp(value).ok());
                starts_at.is_none_or(|start| now >= start) && expires_at.is_none_or(|end| now < end)
            })
            .collect()
    }
}

fn parse_announcement_timestamp(value: &str) -> Result<chrono::DateTime<chrono::Utc>> {
    chrono::DateTime::parse_from_rfc3339(value)
        .map(|timestamp| timestamp.with_timezone(&chrono::Utc))
        .map_err(|error| Error::Provider(format!("invalid announcement timestamp: {error}")))
}

pub(super) fn announcement_cache_path(language: &str) -> Result<PathBuf> {
    let locale = if language == "zh-CN" {
        "zh-CN"
    } else {
        "en-US"
    };
    Ok(config::cache_dir()?
        .join("announcements")
        .join(format!("{locale}.json")))
}

pub(super) async fn write_announcement_cache(
    path: &FilePath,
    payload: &AnnouncementsPayload,
) -> Result<()> {
    if let Some(parent) = path.parent() {
        tokio::fs::create_dir_all(parent).await?;
    }
    let bytes = serde_json::to_vec(payload)?;
    let file_name = path
        .file_name()
        .and_then(|name| name.to_str())
        .unwrap_or("announcements.json");
    let temporary = path.with_file_name(format!(".{file_name}.{}.tmp", Uuid::new_v4()));
    tokio::fs::write(&temporary, bytes).await?;
    if let Err(error) = tokio::fs::rename(&temporary, path).await {
        let _ = tokio::fs::remove_file(&temporary).await;
        return Err(error.into());
    }
    Ok(())
}

impl PromotionsPayload {
    pub(super) fn into_menu_slots(mut self) -> Result<Vec<AdSlot>> {
        self.slots
            .retain(|slot| slot.enabled && slot.placement == AdPlacement::Menu);
        self.slots
            .sort_by_key(|slot| std::cmp::Reverse(slot.priority));
        for slot in &mut self.slots {
            validate_slot_media(&mut slot.target, &mut slot.content)?;
        }
        Ok(self.slots)
    }
}

impl AdRuntime {
    pub(super) async fn cache_images(&mut self, client: &reqwest::Client) {
        let urls = self
            .announcements
            .iter()
            .flat_map(|item| [&item.target.image_url, &item.content.image_url])
            .chain(
                self.promotions
                    .iter()
                    .flat_map(|slot| [&slot.target.image_url, &slot.content.image_url]),
            )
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
        for item in &mut self.announcements {
            if let Some(url) = cached_urls.get(item.target.image_url.as_str()) {
                item.target.image_url.clone_from(url);
            }
            if let Some(url) = cached_urls.get(item.content.image_url.as_str()) {
                item.content.image_url.clone_from(url);
            }
        }
        for slot in &mut self.promotions {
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
    fn validates_and_sorts_separate_announcements_and_promotions() {
        let announcements: AnnouncementsPayload = serde_json::from_value(serde_json::json!({
            "schemaVersion": 1,
            "items": [
                {
                    "id": "card-notice",
                    "version": "1",
                    "priority": 10,
                    "enabled": true,
                    "target": {
                        "title": "侧边栏公告",
                        "description": "默认 card 形态"
                    },
                    "content": {
                        "title": "公告详情",
                        "description": "这是一条纯文字公告内容。"
                    }
                },
                {
                    "id": "modal-notice",
                    "version": "1",
                    "display": "modal",
                    "keepInSidebar": true,
                    "priority": 100,
                    "dismissible": false,
                    "enabled": true,
                    "content": {
                        "title": "重要弹窗公告",
                        "description": "无 target 时自动回退到 content 标题",
                        "buttons": [
                            {
                                "label": "加入交流群",
                                "action": { "type": "open_browser", "url": "https://example.com/group" }
                            },
                            {
                                "label": "访问 GitHub",
                                "action": { "type": "open_browser", "url": "https://github.com/chuzhongyun/crbyok" }
                            }
                        ]
                    }
                }
            ]
        }))
        .unwrap();

        let validated_announcements = announcements
            .validate()
            .unwrap()
            .into_active_items(chrono::Utc::now());
        assert_eq!(validated_announcements.len(), 2);
        assert_eq!(validated_announcements[0].id, "modal-notice");
        assert_eq!(
            validated_announcements[0].display,
            AnnouncementDisplay::Modal
        );
        assert!(validated_announcements[0].keep_in_sidebar);
        assert!(!validated_announcements[0].dismissible);
        assert_eq!(validated_announcements[0].target.title, "重要弹窗公告");
        assert_eq!(validated_announcements[0].content.buttons.len(), 2);
        assert_eq!(validated_announcements[1].id, "card-notice");
        assert!(validated_announcements[1].content.buttons.is_empty());
        assert_eq!(
            validated_announcements[1].display,
            AnnouncementDisplay::Card
        );
        assert!(validated_announcements[1].dismissible);

        let promotions: PromotionsPayload = serde_json::from_value(serde_json::json!({
            "slots": [
                {
                    "id": "low-promo",
                    "priority": 5,
                    "enabled": true,
                    "placement": "menu",
                    "target": { "title": "低优先级推广", "description": "" },
                    "content": { "title": "推广", "description": "推广说明" }
                },
                {
                    "id": "high-promo",
                    "priority": 20,
                    "enabled": true,
                    "placement": "menu",
                    "target": { "title": "高优先级推广", "description": "" },
                    "content": { "title": "高优推广", "description": "推广说明" }
                }
            ]
        }))
        .unwrap();

        let validated_promotions = promotions.into_menu_slots().unwrap();
        assert_eq!(validated_promotions.len(), 2);
        assert_eq!(validated_promotions[0].id, "high-promo");
        assert!(validated_promotions[0].dismissible);
        assert_eq!(validated_promotions[1].id, "low-promo");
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

    #[test]
    fn rejects_invalid_announcement_schema_version_and_window() {
        let base_item = |extra: serde_json::Value| {
            let mut item = serde_json::json!({
                "id": "notice-1",
                "version": "1",
                "enabled": true,
                "content": { "title": "公告" }
            });
            if let (Some(dst), Some(src)) = (item.as_object_mut(), extra.as_object()) {
                for (k, v) in src {
                    dst.insert(k.clone(), v.clone());
                }
            }
            item
        };

        let bad_schema: AnnouncementsPayload = serde_json::from_value(serde_json::json!({
            "schemaVersion": 2,
            "items": [base_item(serde_json::json!({}))]
        }))
        .unwrap();
        assert!(bad_schema.validate().is_err());

        let empty_version: AnnouncementsPayload = serde_json::from_value(serde_json::json!({
            "schemaVersion": 1,
            "items": [base_item(serde_json::json!({ "version": "   " }))]
        }))
        .unwrap();
        assert!(empty_version.validate().is_err());

        let bad_timestamp: AnnouncementsPayload = serde_json::from_value(serde_json::json!({
            "schemaVersion": 1,
            "items": [base_item(serde_json::json!({ "startsAt": "not-a-date" }))]
        }))
        .unwrap();
        assert!(bad_timestamp.validate().is_err());

        for (starts_at, expires_at) in [
            ("2026-12-13T10:00:00Z", "2026-12-13T10:00:00Z"),
            ("2026-12-13T12:00:00Z", "2026-12-13T10:00:00Z"),
        ] {
            let bad_window: AnnouncementsPayload = serde_json::from_value(serde_json::json!({
                "schemaVersion": 1,
                "items": [base_item(serde_json::json!({
                    "startsAt": starts_at,
                    "expiresAt": expires_at
                }))]
            }))
            .unwrap();
            assert!(bad_window.validate().is_err());
        }
    }

    #[test]
    fn filters_announcements_by_active_validity_window() {
        let payload = serde_json::from_value::<AnnouncementsPayload>(serde_json::json!({
            "schemaVersion": 1,
            "items": [
                {
                    "id": "windowed",
                    "version": "1",
                    "enabled": true,
                    "startsAt": "2026-12-13T10:00:00Z",
                    "expiresAt": "2026-12-13T12:00:00Z",
                    "content": { "title": "限时公告" }
                },
                {
                    "id": "always-on",
                    "version": "1",
                    "enabled": true,
                    "content": { "title": "常驻公告" }
                }
            ]
        }))
        .unwrap()
        .validate()
        .unwrap();

        let ids_at = |rfc3339: &str| {
            let now = parse_announcement_timestamp(rfc3339).unwrap();
            payload
                .clone()
                .into_active_items(now)
                .into_iter()
                .map(|item| item.id)
                .collect::<Vec<_>>()
        };

        assert_eq!(ids_at("2026-12-13T09:59:59Z"), vec!["always-on"]);
        assert_eq!(
            ids_at("2026-12-13T10:00:00Z"),
            vec!["windowed", "always-on"]
        );
        assert_eq!(
            ids_at("2026-12-13T11:30:00Z"),
            vec!["windowed", "always-on"]
        );
        assert_eq!(ids_at("2026-12-13T12:00:00Z"), vec!["always-on"]);
        assert_eq!(ids_at("2026-12-13T12:00:01Z"), vec!["always-on"]);
    }

    #[tokio::test]
    async fn writes_announcement_cache_atomically_without_leaving_temp_files() {
        let root = tempfile::tempdir().unwrap();
        let cache_path = root.path().join("announcements").join("zh-CN.json");

        let make_payload = |version: &str| -> AnnouncementsPayload {
            serde_json::from_value::<AnnouncementsPayload>(serde_json::json!({
                "schemaVersion": 1,
                "items": [{
                    "id": "about",
                    "version": version,
                    "enabled": true,
                    "content": { "title": format!("公告 {version}") }
                }]
            }))
            .unwrap()
            .validate()
            .unwrap()
        };

        write_announcement_cache(&cache_path, &make_payload("1"))
            .await
            .unwrap();
        write_announcement_cache(&cache_path, &make_payload("2"))
            .await
            .unwrap();

        let bytes = tokio::fs::read(&cache_path).await.unwrap();
        let cached: AnnouncementsPayload = serde_json::from_slice(&bytes).unwrap();
        assert_eq!(cached.schema_version, 1);
        assert_eq!(cached.items.len(), 1);
        assert_eq!(cached.items[0].version, "2");

        let mut entries = Vec::new();
        let mut dir = tokio::fs::read_dir(cache_path.parent().unwrap())
            .await
            .unwrap();
        while let Some(entry) = dir.next_entry().await.unwrap() {
            entries.push(entry.file_name().to_string_lossy().into_owned());
        }
        assert_eq!(entries, vec!["zh-CN.json"]);
    }
}
