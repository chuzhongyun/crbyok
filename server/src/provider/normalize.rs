//! Normalizes provider-specific responses.
use std::sync::Arc;

use tokio_util::sync::CancellationToken;

use crate::model::{
    normalize_provider_tool_call_ids, provider_tool_call_ids_need_normalization, ModelInvocation,
    ModelRequest,
};

use super::{Provider, ProviderStream};

pub(super) struct NormalizedProvider {
    inner: Arc<dyn Provider>,
}

impl NormalizedProvider {
    pub(super) fn new(inner: Arc<dyn Provider>) -> Self {
        Self { inner }
    }
}

impl Provider for NormalizedProvider {
    fn stream(
        &self,
        mut invocation: ModelInvocation,
        cancellation: CancellationToken,
    ) -> ProviderStream {
        // Truncation is provider-visible only and is almost always a no-op.
        // Copy the shared history only when an id actually exceeds the limit,
        // so the common path keeps one immutable snapshot per Run generation.
        if provider_tool_call_ids_need_normalization(&invocation.request.history) {
            let request = ModelRequest {
                prompt: invocation.request.prompt.clone(),
                model: invocation.request.model.clone(),
                history: {
                    let mut history = invocation.request.history.to_vec();
                    normalize_provider_tool_call_ids(&mut history);
                    history.into()
                },
            };
            invocation.request = Arc::new(request);
        }
        self.inner.stream(invocation, cancellation)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{
        ModelSpec, ProjectedContent, ProjectedMessage, PromptSpec, Role, ToolCallContent,
    };
    use crate::provider::ModelEvent;
    use futures_util::StreamExt;

    struct CaptureProvider(std::sync::Mutex<Option<ModelInvocation>>);

    impl Provider for CaptureProvider {
        fn stream(
            &self,
            invocation: ModelInvocation,
            _cancellation: CancellationToken,
        ) -> ProviderStream {
            *self.0.lock().unwrap() = Some(invocation);
            Box::pin(futures_util::stream::iter(
                Vec::<crate::Result<ModelEvent>>::new(),
            ))
        }
    }

    fn invocation(call_id: &str) -> ModelInvocation {
        ModelInvocation {
            call_id: "call".into(),
            run_id: "run".into(),
            conversation_id: "conversation".into(),
            provider_call_index: 0,
            request: Arc::new(ModelRequest::new(
                PromptSpec {
                    instructions: String::new(),
                    tools: Vec::new(),
                },
                ModelSpec::new("model"),
                vec![ProjectedMessage {
                    message_id: "m".into(),
                    role: Role::Assistant,
                    content: ProjectedContent::Assistant {
                        text: String::new(),
                        thinking: String::new(),
                        replay_state: None,
                        calls: vec![ToolCallContent {
                            index: 0,
                            call_id: call_id.into(),
                            name: "read".into(),
                            arguments: serde_json::json!({}),
                        }],
                    },
                }],
            )),
        }
    }

    #[tokio::test]
    async fn short_ids_keep_the_shared_history_allocation() {
        let capture = Arc::new(CaptureProvider(Default::default()));
        let provider = NormalizedProvider::new(capture.clone());
        let original = invocation("short");
        let history = original.request.history.clone();

        let mut stream = provider.stream(original, CancellationToken::new());
        while stream.next().await.is_some() {}

        let seen = capture.0.lock().unwrap().take().unwrap();
        assert!(Arc::ptr_eq(&seen.request.history, &history));
    }

    #[tokio::test]
    async fn long_ids_are_truncated_in_a_private_copy() {
        let capture = Arc::new(CaptureProvider(Default::default()));
        let provider = NormalizedProvider::new(capture.clone());
        let long = "x".repeat(80);
        let original = invocation(&long);
        let history = original.request.history.clone();

        let mut stream = provider.stream(original, CancellationToken::new());
        while stream.next().await.is_some() {}

        let seen = capture.0.lock().unwrap().take().unwrap();
        assert!(!Arc::ptr_eq(&seen.request.history, &history));
        let ProjectedContent::Assistant { calls, .. } = &seen.request.history[0].content else {
            panic!("expected assistant projection");
        };
        assert_eq!(calls[0].call_id.len(), 64);
        let ProjectedContent::Assistant { calls, .. } = &history[0].content else {
            panic!("expected assistant projection");
        };
        assert_eq!(calls[0].call_id, long);
    }
}
