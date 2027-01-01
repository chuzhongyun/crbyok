//! Streams plugin model invocations with slot acquisition, worker execution, and patch persistence.
use async_stream::try_stream;
use tokio_util::sync::CancellationToken;

use super::{
    descriptor::{parse_model_id, PluginModelDescriptor},
    registry::PluginRegistry,
    scheduler,
    state::ResourcePatch,
    wire,
    worker::WorkerStreamItem,
};
use crate::{
    model::ModelInvocation,
    provider::{CallRecorder, ModelEvent, ProviderStream},
    Error,
};

/// 路由分支在建立 Recorder 时需要的插件模型元数据。
#[derive(Clone, Debug)]
pub struct PluginInvocationPlan {
    pub model: PluginModelDescriptor,
    pub request_url: String,
}

/// 插件模型的统一 Provider 流：按首选与并发槽选择账号，经 Worker 执行，
/// 事件与内置 Provider 走同一管道，结束/取消时自动释放槽位并落盘 patch。
pub(crate) fn stream_model(
    registry: PluginRegistry,
    invocation: ModelInvocation,
    cancellation: CancellationToken,
    recorder: Option<CallRecorder>,
    grant: Option<crate::provider::routing::Grant>,
) -> ProviderStream {
    Box::pin(try_stream! {
        let model_id = invocation.request.model.model_id.clone();
        let (plugin_id, provider_id, upstream_id) = parse_model_id(&model_id)
            .map(|(plugin, provider, model)| (plugin.to_owned(), provider.to_owned(), model.to_owned()))
            .ok_or_else(|| Error::Provider(format!("invalid plugin model ID: {model_id}")))?;
        let executable = registry.executable()?;
        let entry = registry.find_entry(&executable, &plugin_id).await?;
        let provider = registry.find_provider(&entry, &provider_id)?.clone();
        let stored = registry
            .state()
            .models(&plugin_id, &provider_id)
            .await?
            .into_iter()
            .find(|model| model.id == upstream_id && !model.image_generation)
            .ok_or_else(|| Error::RunNotFound(format!("plugin model {model_id}")))?;
        let resource = match &provider.resource_type {
            Some(resource_type) => {
                let default_concurrency = registry
                    .find_resource(&entry, resource_type)
                    .ok()
                    .and_then(|resource| resource.default_max_concurrency);
                let (record, guard) = if let Some(g) = &grant {
                    // Group reservations are held by the outer attempt until the stream drops.
                    let record = registry.state().resources(&plugin_id,resource_type).await?.into_iter()
                        .find(|r| Some(&r.id) == g.resource_id.as_ref() && r.state.is_ready(crate::storage::now_ms()))
                        .ok_or_else(|| Error::Config("Reserved plugin account unavailable".into()))?;
                    (record, None)
                } else {
                    let (record, guard) = scheduler::acquire_slot(
                        registry.state(),registry.slots(),&plugin_id,resource_type,default_concurrency,&cancellation,
                    ).await?;
                    (record, Some(guard))
                };
                let record = registry.prepare_resource(&entry, resource_type, record).await?;
                Some((resource_type.clone(), record, guard))
            }
            None => None,
        };
        let request = wire::llm_request(&invocation)?;
        let default_headers = registry.store().default_headers_settings().await?;
        let rendered_default_headers = if default_headers.applies_to_plugin() {
                let headers_map = crate::provider::effective_custom_headers_for_model(
                    &default_headers,
                    false,
                    &serde_json::Value::Null,
                    &invocation.conversation_id,
                    Some(&stored.id),
                )?;
                let mut obj = serde_json::Map::new();
                for (name, value) in &headers_map {
                    if let Ok(text) = value.to_str() {
                        obj.insert(
                            name.as_str().to_owned(),
                            serde_json::Value::String(text.to_owned()),
                        );
                    }
                }
                Some(serde_json::Value::Object(obj))
            } else {
                None
            };
        let mut params = serde_json::json!({
            "providerId": provider_id,
            "model": stored.snapshot(),
            "resource": resource
                .as_ref()
                .map(|(resource_type, record, _)| record.snapshot(resource_type)),
            "request": request,
        });
        if let (Some(headers), Some(map)) = (rendered_default_headers, params.as_object_mut()) {
            map.insert("defaultHeaders".into(), headers);
        }
        let worker = registry.worker(&entry, &executable).await;
        if let Some(g)=&grant{g.check(registry.store(),&registry,&model_id).await?;}
        let mut done=None;
        let mut items = worker
            .invoke_streaming("provider.invoke", params, cancellation.clone(), recorder)
            .await?;
        yield ModelEvent::Start {
            model_call_id: invocation.call_id.clone(),
        };
        while let Some(item) = items.recv().await {
            match item {
                WorkerStreamItem::Event(event) => {
                    let event=wire::model_event(&event)?;
                    if done.is_some(){Err(Error::Protocol("Plugin emitted events after Done".into()))?;}
                    if matches!(event,ModelEvent::Done(_)){done=Some(event);}else{yield event;}
                }
                WorkerStreamItem::Result(result) => {
                    let value = result?;
                    let status = value
                        .get("status")
                        .and_then(serde_json::Value::as_str)
                        .unwrap_or_default();
                    let patch = value
                        .get("patch")
                        .filter(|patch| !patch.is_null())
                        .map(|patch| serde_json::from_value::<ResourcePatch>(patch.clone()))
                        .transpose()?;
                    if let (Some(patch), Some((resource_type, record, _))) =
                        (patch, resource.as_ref())
                    {
                        if let Err(error) = registry
                            .state()
                            .apply_patch(&plugin_id, resource_type, &record.id, patch)
                            .await
                        {
                            if grant.is_some(){Err(Error::Provider("Could not persist plugin resource state".into()))?;}
                            tracing::warn!(
                                plugin = %plugin_id,
                                %error,
                                "failed to apply plugin resource patch"
                            );
                        }
                    }
                    match status {
                        "completed" => {
                            if let Some(event)=done {yield event;}
                            return;
                        }
                        "resource-error" if grant.is_some() && resource.is_some() && done.is_none() && value["httpStatus"]==429 =>{
                            Err(Error::Upstream{status:429,message:"Plugin rate limit".into(),delay:None})?;
                        }
                        "resource-error" if grant.is_some() && resource.is_some() && done.is_none()=>Err(Error::PluginResource)?,
                        "upstream-error" if grant.is_some() && done.is_none()=>{
                            let code=value.get("httpStatus").and_then(|v|v.as_u64()).and_then(|n|u16::try_from(n).ok()).filter(|n|matches!(n,429|502|503|504))
                                .ok_or_else(||Error::Protocol("Invalid upstream error status".into()))?;
                            Err(Error::Upstream{message:format!("Plugin HTTP {code}"),status:code,delay:None})?;
                        }
                        "resource-error" | "request-error" | "upstream-error" => {
                            let message = value
                                .get("message")
                                .and_then(serde_json::Value::as_str)
                                .unwrap_or("plugin provider call failed");
                            Err(Error::Provider(message.to_owned()))?;
                        }
                        status => {
                            Err(Error::Protocol(format!(
                                "unknown plugin provider result: {status}"
                            )))?;
                        }
                    }
                }
            }
        }
        Err(Error::Provider(format!(
            "plugin '{plugin_id}' worker stopped mid-stream"
        )))?;
    })
}

impl PluginRegistry {
    pub(crate) async fn generate_image(
        &self,
        model: &PluginModelDescriptor,
        prompt: &str,
        size: &str,
        conversation: &str,
        settings: Option<&control_api::ImageGenerationSettings>,
    ) -> crate::Result<String> {
        let cancellation = CancellationToken::new();
        let _cancel = cancellation.clone().drop_guard();
        let executable = self.executable()?;
        let entry = self.find_entry(&executable, &model.plugin_id).await?;
        let provider = self.find_provider(&entry, &model.provider_id)?;
        let resource = if let Some(kind) = &provider.resource_type {
            let limit = self.find_resource(&entry, kind)?.default_max_concurrency;
            let (record, guard) = scheduler::acquire_slot(
                self.state(),
                self.slots(),
                &model.plugin_id,
                kind,
                limit,
                &cancellation,
            )
            .await?;
            Some((kind, record, guard))
        } else {
            None
        };
        let stored = self
            .state()
            .models(&model.plugin_id, &model.provider_id)
            .await?
            .into_iter()
            .find(|m| m.id == model.model_id && m.enabled && m.image_generation)
            .ok_or_else(|| Error::Config("Plugin image model unavailable".into()))?;
        let defaults = self.store().default_headers_settings().await?;
        let mut headers = serde_json::Map::new();
        if defaults.applies_to_plugin() {
            let rendered = crate::provider::effective_custom_headers_for_model(
                &defaults,
                false,
                &serde_json::Value::Null,
                conversation,
                Some(&stored.id),
            )?;
            for (name, value) in &rendered {
                if let Ok(v) = value.to_str() {
                    headers.insert(name.to_string(), v.into());
                }
            }
        }
        let params = serde_json::json!({
            "providerId":provider.id,"model":stored.snapshot(),"defaultHeaders":headers,
            "resource":resource.as_ref().map(|(kind,r,_)|r.snapshot(kind)),
            "request":{"prompt":prompt,"size":size}
        });
        let worker = self.worker(&entry, &executable).await;
        let current = self.state().plugin_settings(&model.plugin_id).await?;
        if !current.enabled
            || !model.visible_for(control_api::HarnessClient::Cursor)
            || !current
                .enabled_clients
                .contains(&control_api::HarnessClient::Cursor)
            || !provider.supports_image_generation
        {
            return Err(Error::Config("Plugin image model disabled".into()));
        }
        if let Some(settings) = settings {
            if &self.store().image_settings().await? != settings {
                return Err(Error::Config("Image settings changed".into()));
            }
        }
        let mut result = worker
            .invoke("provider.generateImage", params, cancellation)
            .await?;
        if let Some((kind, record, _)) = resource.as_ref() {
            let patch = result["patch"].take();
            if !patch.is_null() {
                self.state()
                    .apply_patch(
                        &model.plugin_id,
                        kind,
                        &record.id,
                        serde_json::from_value(patch)?,
                    )
                    .await?;
            }
        }
        if result["status"] != "completed" {
            return Err(Error::Provider(
                "Plugin image generation failed. Check model and account.".into(),
            ));
        }
        match result["b64_json"].take() {
            serde_json::Value::String(data) => Ok(data),
            _ => Err(Error::Provider("Plugin did not return a PNG".into())),
        }
    }
}
