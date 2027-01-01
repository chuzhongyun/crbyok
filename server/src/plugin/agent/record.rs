//! One local call per agent prompt. Never record discovery, auth, or the CLI session id.
use crate::{
    model::{NewLlmCall, ProviderType, Usage},
    provider::{CallRecorder, FinishReason},
    storage::Store,
    Error,
};
use serde_json::{json, Value};
use uuid::Uuid;

pub(crate) struct Trace {
    store: Store,
    pub conversation: String,
    run: String,
    source: &'static str,
}

impl Trace {
    pub(crate) fn new(
        store: &Store,
        source: &'static str,
        conversation: &str,
        request: Option<&str>,
    ) -> Self {
        Self {
            store: store.clone(),
            conversation: conversation.to_owned(),
            run: request
                .map(str::to_owned)
                .unwrap_or_else(|| format!("acp:{source}:{}", Uuid::new_v4())),
            source,
        }
    }

    pub(super) async fn start(
        self,
        kind: super::Kind,
        model: &str,
        label: &str,
        effort: Option<&str>,
    ) -> Option<CallRecorder> {
        let endpoint = format!("plugin://{}/{}", kind.id(), self.source);
        let result = CallRecorder::start(
            self.store,
            NewLlmCall {
                call_id: format!("acp:{}:{}:{}", self.source, kind.command(), Uuid::new_v4()),
                run_id: self.run,
                conversation_id: self.conversation,
                provider_call_index: 0,
                model_hash: format!("{}{model}", kind.prefix()),
                provider_type: ProviderType::Plugin,
                provider_url: endpoint.clone(),
                request_type: ProviderType::Plugin,
                request_url: endpoint,
                model_id: model.to_owned(),
                display_name: format!("{} · {label}", kind.name()),
                reasoning_effort: effort.map(str::to_owned),
                fast: false,
                message_count: 1,
                tool_count: 0,
                detailed: false,
            },
        )
        .await;
        let Ok(recorder) = result else {
            tracing::warn!("could not start Agent call record");
            return None;
        };
        Some(recorder)
    }
}

pub(super) async fn request(recorder: &CallRecorder, text: &str) {
    let body = json!({"method":"session/prompt","prompt":[{"type":"text","text":text}]});
    if recorder
        .request(json!({}), body.to_string().into())
        .await
        .is_err()
    {
        tracing::warn!("could not record Antigravity request");
    }
}

pub(super) async fn finish(
    recorder: &CallRecorder,
    result: &Result<Value, &'static str>,
    has_text: bool,
) {
    if let Ok(v) = result {
        let data = &v["usage"];
        let usage = Usage {
            input_tokens: data["inputTokens"].as_u64(),
            // The CLI owns a separate context. Never seed Cursor compaction with it.
            output_tokens: data["outputTokens"].as_u64(),
            total_tokens: data["totalTokens"].as_u64(),
            reasoning_tokens: data["thoughtTokens"].as_u64(),
            cache_read_tokens: data["cachedReadTokens"].as_u64(),
            cache_write_tokens: data["cachedWriteTokens"].as_u64(),
            ..Default::default()
        };
        if usage != Usage::default() {
            let _ = recorder.usage(usage).await;
        }
    }
    let outcome = match result {
        Ok(v) if v["stopReason"] == "end_turn" && has_text => {
            recorder.completed(FinishReason::Stop).await
        }
        Ok(v) if v["stopReason"] == "cancelled" => recorder.cancelled().await,
        _ => {
            let code = result.as_ref().err().copied().unwrap_or("incomplete");
            recorder
                .failed(&Error::Provider(format!("Agent ({code})")))
                .await
        }
    };
    if outcome.is_err() {
        tracing::warn!("could not finish Agent call record");
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn acp_calls_respect_detail_settings_client_filters_and_cursor_message_counts() {
        let dir = tempfile::tempdir().unwrap();
        let store = Store::connect(&format!("sqlite://{}", dir.path().join("db").display()))
            .await
            .unwrap();
        store.set_detailed_logging(false).await.unwrap();
        for source in ["panel", "cursor", "delegate"] {
            let r = Trace::new(&store, source, "chat", None)
                .start(
                    super::super::Kind::Antigravity,
                    "m",
                    "Model",
                    Some("medium"),
                )
                .await
                .unwrap();
            let _guard = r.cancel_on_drop();
            request(&r, "private").await;
            r.response_chunk(b"answer").await.unwrap();
            if source == "panel" {
                finish(&r, &Err("prompt"), false).await;
            } else {
                finish(
                    &r,
                    &Ok(json!({"stopReason":"end_turn","usage":{"inputTokens":15}})),
                    true,
                )
                .await;
            }
        }
        let page = crate::storage::CallPageQuery {
            limit: 10,
            ..Default::default()
        };
        let panel = store
            .call_groups(&page, "session", Some("acp_panel"))
            .await
            .unwrap();
        assert_eq!(panel.calls.len(), 1);
        let call = &panel.calls[0];
        assert_eq!(call.status, "error");
        assert_eq!(call.reasoning_effort.as_deref(), Some("medium"));
        assert_eq!(call.total_tokens, None);
        assert!(store
            .llm_call_request(&call.call_id)
            .await
            .unwrap()
            .is_none());
        assert!(store
            .llm_call_chunks(&call.call_id)
            .await
            .unwrap()
            .is_empty());
        let cursor = store
            .call_groups(&page, "session", Some("cursor"))
            .await
            .unwrap();
        assert_eq!(cursor.calls.len(), 2);
        assert_eq!(cursor.calls[0].input_tokens, Some(15));
        assert!(store.latest_context_usage("chat").await.unwrap().is_none());
        assert_eq!(store.client_activity(0, i64::MAX).await.unwrap().0, Some(1));
    }
}
