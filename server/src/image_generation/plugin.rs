use super::*;

pub(super) async fn resolve(plugins: &PluginRegistry, id: &str) -> Result<PluginModelDescriptor> {
    plugins
        .image_models()
        .await
        .into_iter()
        .find(|m| m.id == id)
        .ok_or_else(|| Error::Config("Image plugin disabled or unavailable".into()))
}

pub(super) async fn generate(store: &Store, req: &Request<'_>, prompt: &str) -> Result<Picture> {
    let registry = req
        .plugins
        .ok_or_else(|| Error::Config("Plugin runtime unavailable".into()))?;
    let m = resolve(registry, &req.candidate.id).await?;
    let url = Candidate::plugin(&m).endpoint;
    let recorder = CallRecorder::start(
        store.clone(),
        NewLlmCall {
            call_id: req.call_id.clone(),
            run_id: req.run.into(),
            conversation_id: req.conversation.into(),
            provider_call_index: 0,
            model_hash: m.id.clone(),
            provider_type: ProviderType::Plugin,
            provider_url: url.clone(),
            request_type: ProviderType::Plugin,
            request_url: url,
            model_id: m.model_id.clone(),
            display_name: m.display_name.clone(),
            reasoning_effort: None,
            fast: false,
            message_count: 1,
            tool_count: 0,
            detailed: false,
        },
    )
    .await?;
    let _guard = recorder.cancel_on_drop();
    recorder
        .request(json!({}), json!({"size":req.size,"n":1}).to_string().into())
        .await?;
    let result = tokio::time::timeout(Duration::from_secs(180), async {
        let png = registry
            .generate_image(&m, prompt, req.size, req.conversation, req.settings)
            .await?;
        tokio::task::spawn_blocking(move || output::decode_png(&png))
            .await
            .map_err(|_| Error::Provider("Image decoding failed".into()))?
    })
    .await
    .unwrap_or_else(|_| {
        Err(Error::Provider(
            "Image plugin timed out. Do not retry automatically.".into(),
        ))
    });
    match &result {
        Ok(_) => recorder.completed(FinishReason::Stop).await?,
        Err(err) => recorder.failed(err).await?,
    }
    result
}
