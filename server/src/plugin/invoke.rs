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
            .find(|model| model.id == upstream_id)
            .ok_or_else(|| Error::RunNotFound(format!("plugin model {model_id}")))?;
        let resource = match &provider.resource_type {
            Some(resource_type) => {
                let default_concurrency = registry
                    .find_resource(&entry, resource_type)
                    .ok()
                    .and_then(|resource| resource.default_max_concurrency);
                let (record, guard) = scheduler::acquire_slot(
                    registry.state(),
                    registry.slots(),
                    &plugin_id,
                    resource_type,
                    default_concurrency,
                    &cancellation,
                )
                .await?;
                Some((resource_type.clone(), record, guard))
            }
            None => None,
        };
        let request = wire::llm_request(&invocation)?;
        let plugin_settings = registry
            .state()
            .plugin_settings(&plugin_id)
            .await
            .unwrap_or_default();
        let rendered_default_headers = if plugin_settings.ignore_default_headers {
            None
        } else {
            let default_headers = registry.store().default_headers_settings().await?;
            if default_headers.enabled && !default_headers.headers.is_empty() {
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
            }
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
        let mut items = worker
            .invoke_streaming("provider.invoke", params, cancellation.clone(), recorder)
            .await?;
        yield ModelEvent::Start {
            model_call_id: invocation.call_id.clone(),
        };
        while let Some(item) = items.recv().await {
            match item {
                WorkerStreamItem::Event(event) => {
                    yield wire::model_event(&event)?;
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
                            tracing::warn!(
                                plugin = %plugin_id,
                                %error,
                                "failed to apply plugin resource patch"
                            );
                        }
                    }
                    match status {
                        "completed" => return,
                        "resource-error" | "request-error" => {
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
