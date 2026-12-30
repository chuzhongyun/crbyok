//! One explicit, non-retrying Images API request. The Cursor client owns files.
mod gemini;
mod output;
mod plugin;
use crate::{
    model::{ModelConfig, ModelType, NewLlmCall, ProviderType},
    plugin::{PluginModelDescriptor, PluginRegistry},
    provider::{CallRecorder, FinishReason},
    storage::Store,
    Error, Result,
};
use control_api::{ImageGenerationMode as Mode, ImageGenerationPreview, ImageGenerationSettings};
pub(crate) use output::Picture;
use serde_json::json;
use std::time::{Duration, Instant};

#[derive(Clone, Debug)]
pub struct Candidate {
    pub id: String,
    pub label: String,
    provider: String,
    endpoint: String,
    model_id: String,
}

fn endpoint(base: &str, full: bool) -> Result<String> {
    let url =
        reqwest::Url::parse(base).map_err(|_| Error::Config("Invalid image service URL".into()))?;
    let path = url.path().trim_end_matches('/');
    if !url.username().is_empty()
        || url.password().is_some()
        || ["/chat/completions", "/responses", "/messages"]
            .iter()
            .any(|suffix| path.ends_with(suffix))
    {
        return Err(Error::Config(
            "Use a provider base URL or an Images endpoint".into(),
        ));
    }
    if full || path.ends_with("/images/generations") {
        return crate::model::normalize_request_url(base);
    }
    crate::model::append_standard_endpoint(base, "/v1/images/generations")
}

impl Candidate {
    pub(crate) fn plugin(m: &PluginModelDescriptor) -> Self {
        Self {
            id: m.id.clone(),
            label: format!("{} · {} ({})", m.plugin_name, m.display_name, m.model_id),
            provider: m.plugin_id.clone(),
            endpoint: format!("plugin://{}/{}", m.plugin_id, m.provider_id),
            model_id: m.model_id.clone(),
        }
    }
    pub(crate) fn new(m: &ModelConfig) -> Result<Self> {
        let endpoint = if m.model_type == ModelType::Gemini {
            gemini::endpoint(m)?
        } else {
            endpoint(&m.base_url, m.use_full_url)?
        };
        let label = format!(
            "{} · {} ({})",
            m.group_name.as_deref().unwrap_or("OpenAI"),
            m.display_name,
            m.model_id
        );
        Ok(Self {
            id: m.id.clone(),
            label,
            provider: m.provider_id.clone(),
            endpoint,
            model_id: m.model_id.clone(),
        })
    }
}

pub(crate) struct Request<'a> {
    pub candidate: &'a Candidate,
    pub plugins: Option<&'a PluginRegistry>,
    pub settings: Option<&'a ImageGenerationSettings>,
    pub prompt: &'a str,
    pub size: &'a str,
    pub conversation: &'a str,
    pub run: &'a str,
    pub call_id: String,
}

pub(crate) async fn test(
    store: &Store,
    plugins: &PluginRegistry,
    id: &str,
) -> Result<ImageGenerationPreview> {
    let start = Instant::now();
    let candidate = if crate::plugin::parse_model_id(id).is_some() {
        Candidate::plugin(&plugin::resolve(plugins, id).await?)
    } else {
        Candidate::new(&resolve(store, id).await?)?
    };
    let picture = generate(
        store,
        Request {
            plugins: Some(plugins),
            candidate: &candidate,
            settings: None,
            prompt: "A small green leaf on a plain white background.",
            size: "1024x1024",
            conversation: "image-test",
            run: "image-test",
            call_id: format!("image-test-{}", uuid::Uuid::new_v4()),
        },
    )
    .await?;
    Ok(ImageGenerationPreview {
        preview: picture.preview,
        elapsed_ms: start.elapsed().as_millis() as u64,
    })
}

async fn resolve(store: &Store, id: &str) -> Result<ModelConfig> {
    store
        .image_models()
        .await?
        .into_iter()
        .find(|m| m.id == id)
        .ok_or_else(|| Error::Config("Image model disabled or unavailable".into()))
}

async fn verify_settings(store: &Store, req: &Request<'_>) -> Result<()> {
    if let Some(settings) = req.settings {
        let current = store.image_settings().await?;
        if current.mode == Mode::Off || &current != settings {
            return Err(Error::Config(
                "Image generation settings changed. Request cancelled.".into(),
            ));
        }
    }
    Ok(())
}

pub(crate) async fn generate(store: &Store, req: Request<'_>) -> Result<Picture> {
    let candidate = req.candidate;
    let privacy = store.redaction_settings().await?;
    let mut prompt = req.prompt.trim().to_owned();
    if prompt.is_empty() || prompt.len() > 32000 {
        return Err(Error::Config("Empty or too long image description".into()));
    }
    if privacy.is_active() && !privacy.is_provider_unmasked(&candidate.provider) {
        let checked = crate::redaction::RedactionEngine::new()
            .preview(&privacy, &prompt)
            .await?;
        if checked.blocked
            || checked.model_degraded
            || (!checked.hits.is_empty() && privacy.sensitive_route_model_id.is_some())
        {
            return Err(Error::Config(
                "Image generation stopped by privacy settings".into(),
            ));
        }
        prompt = checked.masked_text;
    }
    verify_settings(store, &req).await?;
    if crate::plugin::parse_model_id(&candidate.id).is_some() {
        return plugin::generate(store, &req, &prompt).await;
    }
    let m = resolve(store, &candidate.id).await?;
    let url = Candidate::new(&m)?.endpoint;
    let gemini = m.model_type == ModelType::Gemini;
    let protocol = if gemini {
        ProviderType::Gemini
    } else {
        ProviderType::OpenAiImages
    };
    if m.provider_id != candidate.provider
        || url != candidate.endpoint
        || m.model_id != candidate.model_id
    {
        return Err(Error::Config(
            "Image provider changed. Please select it again.".into(),
        ));
    }
    let headers = crate::provider::effective_custom_headers_for_model(
        &store.default_headers_settings().await?,
        m.custom_headers_enabled,
        &m.custom_headers,
        req.conversation,
        Some(&m.model_id),
    )?;
    let client = crate::network::client_builder(store)
        .await?
        .redirect(reqwest::redirect::Policy::none())
        .retry(reqwest::retry::never())
        .timeout(Duration::from_secs(180))
        .build()?;
    let key = store.model_api_key(&m).await?;
    let auth = headers.contains_key("authorization") || headers.contains_key("x-goog-api-key");
    let mut request = client.post(&url).headers(headers);
    if !key.is_empty() && !auth {
        request = if gemini {
            request.header("x-goog-api-key", key)
        } else {
            request.bearer_auth(key)
        };
    }
    let body = if gemini {
        gemini::body(&prompt, req.size)
    } else {
        json!({"model":m.model_id,"prompt":prompt,"size":req.size,"n":1})
    };
    let request = request
        .json(&body)
        .build()
        .map_err(|_| Error::Config("Invalid image request headers".into()))?;
    if req.settings.is_some() {
        verify_settings(store, &req).await?;
        let current_model = resolve(store, &candidate.id).await?;
        if current_model.base_url != m.base_url
            || current_model.use_full_url != m.use_full_url
            || current_model.model_id != m.model_id
            || current_model.provider_id != m.provider_id
        {
            return Err(Error::Config("Image provider changed".into()));
        }
    }
    let mut public_url =
        reqwest::Url::parse(&url).map_err(|_| Error::Config("Invalid image URL".into()))?;
    public_url.set_query(None);
    let recorder = CallRecorder::start(
        store.clone(),
        NewLlmCall {
            call_id: req.call_id,
            run_id: req.run.to_string(),
            conversation_id: req.conversation.to_string(),
            provider_call_index: 0,
            model_hash: m.id,
            provider_type: protocol,
            provider_url: public_url.to_string(),
            request_type: protocol,
            request_url: public_url.to_string(),
            model_id: m.model_id,
            display_name: m.display_name,
            reasoning_effort: None,
            fast: false,
            message_count: 1,
            tool_count: 0,
            detailed: false,
        },
    )
    .await?;
    let _guard = recorder.cancel_on_drop();
    let result = send(&recorder, client, request, req.size, gemini).await;
    match &result {
        Ok(_) => recorder.completed(FinishReason::Stop).await?,
        Err(err) => recorder.failed(err).await?,
    }
    result
}

async fn send(
    recorder: &CallRecorder,
    client: reqwest::Client,
    request: reqwest::Request,
    size: &str,
    gemini: bool,
) -> Result<Picture> {
    recorder
        .request(json!({}), json!({"size":size,"n":1}).to_string().into())
        .await?;
    let mut response=client.execute(request).await.map_err(|_| {
        Error::Provider("Image request interrupted or timed out. It may have been billed. Do not retry automatically.".into())
    })?;
    let status = response.status();
    recorder.response_headers(status.as_u16()).await?;
    if !status.is_success() {
        return Err(Error::Provider(format!(
            "Image service returned HTTP {status}"
        )));
    }
    let mut bytes = Vec::new();
    while let Some(chunk) = response
        .chunk()
        .await
        .map_err(|_| Error::Provider("Incomplete image response".into()))?
    {
        if bytes.len() + chunk.len() > 24 * 1024 * 1024 {
            return Err(Error::Provider("Image response exceeds 24 MiB".into()));
        }
        bytes.extend_from_slice(&chunk);
    }
    let (picture, usage) = tokio::task::spawn_blocking(move || {
        if gemini {
            gemini::decode(&bytes)
        } else {
            output::decode(&bytes)
        }
    })
    .await
    .map_err(|_| Error::Provider("Image decoding failed".into()))??;
    if let Some(usage) = usage {
        recorder.usage(usage).await?;
    }
    Ok(picture)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn image_generation_endpoint() {
        for url in [
            "https://test.local",
            "https://test.local/v1/",
            "https://test.local/v1/images/generations",
        ] {
            assert_eq!(
                endpoint(url, false).unwrap(),
                "https://test.local/v1/images/generations"
            );
        }
        assert!(endpoint("https://test.local/v1/chat/completions", true).is_err());
    }
}
