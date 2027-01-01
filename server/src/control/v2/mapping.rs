//! Maps server domain records onto the published v2 contract.
//!
//! Keeping every conversion here means handlers stay thin and the contract can
//! only change by changing [`control_api`], not by drifting field by field.
use std::collections::BTreeMap;

use control_api as api;
use serde_json::{Map, Value};

use crate::{
    control::{
        selftest::{CheckStatus, SelfTestReport},
        service::{
            CallSummary, CursorTraceArtifactDetail, CursorTraceDetail, ModelConnectivityResult,
        },
    },
    local_app::{
        CaState, CursorAccountMode, CursorCompatibility, CursorHarnessStatus, IntegrationState,
        LinuxCaTrustStatus, MoltenRelayState, SwitchCursorAccountTarget,
    },
    model::{
        CursorRunTraceSummary, LlmCallRequest, LlmCallResponseChunk, LlmCallSummary, ModelConfig,
        ModelConfigInput, Overview, ProviderConfig, ProviderConfigInput, ProviderModelConfig,
        ProviderModelInput, ProviderModelUpdateInput, TokenUsageGranularity,
    },
    storage::{
        CommitPromptLocale, ConversationUsage, DefaultHeadersProviderScope, MaintenanceStatus,
        ProxyMode, ProxySettings, PruneDisposition, PruneMode, PruneOutcome, QuotaLevel,
        QuotaStatus, RunModeSettings, StorageAuditEvent, StorageJob, StorageJobKind,
        StorageJobStatus, StorageReport, TabMode, TabSettings, TableUsageReport, VacuumSkip,
    },
};

pub(super) fn provider_model(model: &ProviderModelConfig) -> api::ProviderModel {
    api::ProviderModel {
        image_generation: model.image_generation,
        id: model.id.clone(),
        provider_id: model.provider_id.clone(),
        sort_order: model.sort_order,
        model_id: model.model_id.clone(),
        display_name: model.display_name.clone(),
        tooltip_data: model.tooltip_data.clone(),
        visible_clients: model.visible_clients.clone(),
        reasoning_effort: model.reasoning_effort.clone(),
        supported_reasoning_levels: model.supported_reasoning_levels.clone(),
        context_window_tokens: model.context_window_tokens,
        max_completion_tokens: model.max_completion_tokens,
        anthropic_max_tokens: model.anthropic_max_tokens,
        anthropic_thinking_effort: model.anthropic_thinking_effort.clone(),
        thinking_budget_tokens: model.thinking_budget_tokens,
        preset_context: model.preset_context.clone(),
        preset_effort: model.preset_effort.clone(),
        preset_fast: model.preset_fast,
        created_at_ms: model.created_at_ms,
        updated_at_ms: model.updated_at_ms,
    }
}

pub(super) fn provider(config: &ProviderConfig) -> api::Provider {
    api::Provider {
        id: config.id.clone(),
        sort_order: config.sort_order,
        name: config.name.clone(),
        icon: config.icon.clone(),
        enabled: config.enabled,
        enabled_clients: config.enabled_clients.clone(),
        model_type: model_type(config.model_type),
        base_url: config.base_url.clone(),
        use_full_url: config.use_full_url,
        has_secret: config.has_secret,
        openai_endpoint: config.openai_endpoint.clone(),
        openai_extra_params_enabled: config.openai_extra_params_enabled,
        openai_extra_params: object_map(&config.openai_extra_params),
        custom_headers_enabled: config.custom_headers_enabled,
        custom_headers: string_map(&config.custom_headers),
        anthropic_extra_params_enabled: config.anthropic_extra_params_enabled,
        anthropic_extra_params: object_map(&config.anthropic_extra_params),
        discovered_models: config.discovered_models.clone(),
        discovered_at_ms: config.discovered_at_ms,
        models: config.models.iter().map(provider_model).collect(),
        created_at_ms: config.created_at_ms,
        updated_at_ms: config.updated_at_ms,
    }
}

pub(super) fn provider_model_input(input: api::ProviderModelInput) -> ProviderModelInput {
    ProviderModelInput {
        image_generation: input.image_generation,
        model_id: input.model_id,
        display_name: input.display_name,
        tooltip_data: input.tooltip_data,
        visible_clients: input.visible_clients,
        reasoning_effort: input.reasoning_effort,
        supported_reasoning_levels: input.supported_reasoning_levels,
        context_window_tokens: input.context_window_tokens,
        max_completion_tokens: input.max_completion_tokens,
        anthropic_max_tokens: input.anthropic_max_tokens,
        anthropic_thinking_effort: input.anthropic_thinking_effort,
        thinking_budget_tokens: input.thinking_budget_tokens,
        preset_context: input.preset_context,
        preset_effort: input.preset_effort,
        preset_fast: input.preset_fast,
    }
}

pub(super) fn provider_model_update_input(
    input: api::ProviderModelUpdateInput,
) -> ProviderModelUpdateInput {
    ProviderModelUpdateInput {
        image_generation: input.image_generation,
        display_name: input.display_name,
        tooltip_data: input.tooltip_data,
        visible_clients: input.visible_clients,
        reasoning_effort: input.reasoning_effort,
        supported_reasoning_levels: input.supported_reasoning_levels,
        context_window_tokens: input.context_window_tokens,
        max_completion_tokens: input.max_completion_tokens,
        anthropic_max_tokens: input.anthropic_max_tokens,
        anthropic_thinking_effort: input.anthropic_thinking_effort,
        thinking_budget_tokens: input.thinking_budget_tokens,
        preset_context: input.preset_context,
        preset_effort: input.preset_effort,
        preset_fast: input.preset_fast,
    }
}

pub(super) fn provider_input(input: api::ProviderInput) -> ProviderConfigInput {
    let (api_key, clear_credential) = match input.credential {
        api::CredentialMutation::Keep => (None, false),
        api::CredentialMutation::Replace { value } => (Some(value), false),
        api::CredentialMutation::Clear => (Some(String::new()), true),
    };
    ProviderConfigInput {
        sort_order: input.sort_order,
        name: input.name,
        icon: input.icon,
        enabled: input.enabled,
        enabled_clients: input.enabled_clients,
        model_type: domain_model_type(input.model_type),
        base_url: input.base_url,
        use_full_url: input.use_full_url,
        api_key,
        clear_credential,
        openai_endpoint: input.openai_endpoint,
        openai_extra_params_enabled: input.openai_extra_params_enabled,
        openai_extra_params: json_object(input.openai_extra_params),
        custom_headers_enabled: input.custom_headers_enabled,
        custom_headers: string_object(input.custom_headers),
        anthropic_extra_params_enabled: input.anthropic_extra_params_enabled,
        anthropic_extra_params: json_object(input.anthropic_extra_params),
        discovered_models: input.discovered_models,
        models: input.models.into_iter().map(provider_model_input).collect(),
    }
}

pub(super) fn model(config: &ModelConfig) -> api::Model {
    api::Model {
        id: config.id.clone(),
        sort_order: config.sort_order,
        display_name: config.display_name.clone(),
        group_name: config.group_name.clone(),
        provider_icon: config.provider_icon.clone(),
        visible_clients: config.visible_clients.clone(),
        model_type: model_type(config.model_type),
        base_url: config.base_url.clone(),
        use_full_url: config.use_full_url,
        has_secret: config.has_secret,
        tooltip_data: config.tooltip_data.clone(),
        model_id: config.model_id.clone(),
        reasoning_effort: config.reasoning_effort.clone(),
        openai_endpoint: config.openai_endpoint.clone(),
        openai_extra_params_enabled: config.openai_extra_params_enabled,
        openai_extra_params: object_map(&config.openai_extra_params),
        custom_headers_enabled: config.custom_headers_enabled,
        custom_headers: string_map(&config.custom_headers),
        anthropic_extra_params_enabled: config.anthropic_extra_params_enabled,
        anthropic_extra_params: object_map(&config.anthropic_extra_params),
        context_window_tokens: config.context_window_tokens,
        max_completion_tokens: config.max_completion_tokens,
        anthropic_max_tokens: config.anthropic_max_tokens,
        anthropic_thinking_effort: config.anthropic_thinking_effort.clone(),
        thinking_budget_tokens: config.thinking_budget_tokens,
        preset_context: config.preset_context.clone(),
        preset_effort: config.preset_effort.clone(),
        preset_fast: config.preset_fast,
        created_at_ms: config.created_at_ms,
        updated_at_ms: config.updated_at_ms,
    }
}

pub(super) fn model_input(input: api::ModelInput) -> ModelConfigInput {
    let (api_key, clear_credential) = match input.credential {
        api::CredentialMutation::Keep => (None, false),
        api::CredentialMutation::Replace { value } => (Some(value), false),
        api::CredentialMutation::Clear => (Some(String::new()), true),
    };
    ModelConfigInput {
        sort_order: input.sort_order,
        display_name: input.display_name,
        group_name: input.group_name,
        visible_clients: input.visible_clients,
        model_type: domain_model_type(input.model_type),
        base_url: input.base_url,
        use_full_url: input.use_full_url,
        api_key,
        clear_credential,
        tooltip_data: input.tooltip_data,
        model_id: input.model_id,
        reasoning_effort: input.reasoning_effort,
        supported_reasoning_levels: input.supported_reasoning_levels,
        openai_endpoint: input.openai_endpoint,
        openai_extra_params_enabled: input.openai_extra_params_enabled,
        openai_extra_params: json_object(input.openai_extra_params),
        custom_headers_enabled: input.custom_headers_enabled,
        custom_headers: string_object(input.custom_headers),
        anthropic_extra_params_enabled: input.anthropic_extra_params_enabled,
        anthropic_extra_params: json_object(input.anthropic_extra_params),
        context_window_tokens: input.context_window_tokens,
        max_completion_tokens: input.max_completion_tokens,
        anthropic_max_tokens: input.anthropic_max_tokens,
        anthropic_thinking_effort: input.anthropic_thinking_effort,
        thinking_budget_tokens: input.thinking_budget_tokens,
        preset_context: input.preset_context,
        preset_effort: input.preset_effort,
        preset_fast: input.preset_fast,
    }
}

pub(super) fn discovery_input(
    input: api::ModelDiscoveryInput,
) -> super::super::ModelDiscoveryInput {
    super::super::ModelDiscoveryInput {
        model_type: domain_model_type(input.model_type),
        base_url: input.base_url,
        api_key: input.api_key,
        custom_headers_enabled: input.custom_headers_enabled,
        custom_headers: string_object(input.custom_headers),
    }
}

pub(super) fn connectivity(result: ModelConnectivityResult) -> api::ModelConnectivityResult {
    api::ModelConnectivityResult {
        duration_ms: result.duration_ms,
        first_valid_response_ms: result.first_valid_response_ms,
        output_tokens: result.output_tokens,
        tokens_per_second: result.tokens_per_second,
        tokens_estimated: result.tokens_estimated,
        output: result.output,
    }
}

pub(super) fn call(summary: &CallSummary) -> api::CallSummary {
    let mut call = call_summary(summary.route, &summary.call);
    call.call_kind = summary.call_kind.to_owned();
    call
}

pub(super) fn call_summary(route: &str, call: &LlmCallSummary) -> api::CallSummary {
    api::CallSummary {
        agent_details: None,
        call_kind: "provider_llm".into(),
        routing: call.routing.clone(),
        failover: call.failover.clone(),
        cursor_http_version: call.cursor_http_version.clone(),
        route: route.into(),
        call_id: call.call_id.clone(),
        run_id: call.run_id.clone(),
        conversation_id: call.conversation_id.clone(),
        provider_call_index: call.provider_call_index,
        model_hash: call.model_hash.clone(),
        provider_type: call.provider_type.clone(),
        provider_url: call.provider_url.clone(),
        request_type: call.request_type.clone(),
        request_url: call.request_url.clone(),
        model_id: call.model_id.clone(),
        display_name: call.display_name.clone(),
        reasoning_effort: call.reasoning_effort.clone(),
        fast: call.fast,
        status: call.status.clone(),
        finish_reason: call.finish_reason.clone(),
        created_at_ms: call.created_at_ms,
        request_started_at_ms: call.request_started_at_ms,
        response_headers_at_ms: call.response_headers_at_ms,
        first_event_at_ms: call.first_event_at_ms,
        first_text_at_ms: call.first_text_at_ms,
        first_valid_response_at_ms: call.first_valid_response_at_ms,
        finished_at_ms: call.finished_at_ms,
        queue_ms: call.queue_ms,
        ttfb_ms: call.ttfb_ms,
        ttft_ms: call.ttft_ms,
        ttfr_ms: call.ttfr_ms,
        duration_ms: call.duration_ms,
        input_tokens: call.input_tokens,
        output_tokens: call.output_tokens,
        total_tokens: call.total_tokens,
        cache_read_tokens: call.cache_read_tokens,
        cache_write_tokens: call.cache_write_tokens,
        reasoning_tokens: call.reasoning_tokens,
        message_count: call.message_count,
        tool_count: call.tool_count,
        request_bytes: call.request_bytes,
        response_bytes: call.response_bytes,
        stream_event_count: call.stream_event_count,
        http_status: call.http_status,
        error_kind: call.error_kind.clone(),
        error_message: call.error_message.clone(),
        detailed: call.detailed,
        redaction: call.redaction.as_ref().map(redaction_audit),
    }
}

fn redaction_audit(audit: &crate::redaction::RedactionAudit) -> api::RedactionAudit {
    api::RedactionAudit {
        total_masked: audit.total_masked,
        total_warned: audit.total_warned,
        blocked: audit.blocked,
        rerouted_to: audit.rerouted_to.clone(),
        restored: audit.restored,
        unresolved: audit.unresolved,
        model_degraded: audit.model_degraded,
        items: audit
            .items
            .iter()
            .map(|item| api::RedactionAuditItem {
                placeholder: item.placeholder.clone(),
                kind: item.kind.clone(),
                finder: item.finder.clone(),
                head: item.head.clone(),
                len: item.len,
                count: item.count,
                restored: item.restored,
                action: match item.action {
                    crate::redaction::RedactionAction::Mask => api::RedactionAction::Mask,
                    crate::redaction::RedactionAction::Warn => api::RedactionAction::Warn,
                    crate::redaction::RedactionAction::Block => api::RedactionAction::Block,
                },
            })
            .collect(),
    }
}

pub(super) fn call_request(request: LlmCallRequest) -> api::CallRequest {
    api::CallRequest {
        headers: request.headers,
        body: request.body,
        byte_count: request.byte_count,
    }
}

pub(super) fn call_response(
    chunks: Vec<LlmCallResponseChunk>,
    total_chunks: i64,
    has_more: bool,
) -> api::CallResponse {
    api::CallResponse {
        chunks: chunks.into_iter().map(call_chunk).collect(),
        total_chunks,
        has_more,
    }
}

fn call_chunk(chunk: LlmCallResponseChunk) -> api::CallResponseChunk {
    api::CallResponseChunk {
        seq: chunk.seq,
        received_offset_ms: chunk.received_offset_ms,
        data: chunk.data,
        byte_count: chunk.byte_count,
    }
}

pub(super) fn trace(detail: CursorTraceDetail) -> api::CursorTraceDetail {
    api::CursorTraceDetail {
        trace: trace_summary(detail.trace),
        artifacts: detail.artifacts.into_iter().map(trace_artifact).collect(),
    }
}

pub(super) fn trace_summary(trace: CursorRunTraceSummary) -> api::CursorTraceSummary {
    api::CursorTraceSummary {
        request_id: trace.request_id,
        conversation_id: trace.conversation_id,
        route: trace.route,
        model_id: trace.model_id,
        status: trace.status,
        request_bytes: trace.request_bytes,
        response_bytes: trace.response_bytes,
        response_event_count: trace.response_event_count,
        http_status: trace.http_status,
        received_at_ms: trace.received_at_ms,
        first_response_at_ms: trace.first_response_at_ms,
        finished_at_ms: trace.finished_at_ms,
        error_message: trace.error_message,
    }
}

fn trace_artifact(artifact: CursorTraceArtifactDetail) -> api::CursorTraceArtifact {
    api::CursorTraceArtifact {
        seq: artifact.seq,
        artifact_type: artifact.artifact_type,
        source: artifact.source,
        metadata: artifact.metadata,
        created_at_ms: artifact.created_at_ms,
        byte_count: artifact.byte_count.min(i64::MAX as usize) as i64,
        encoding: artifact.encoding.into(),
        data: artifact.data,
    }
}

fn model_type(value: crate::model::ModelType) -> api::ModelType {
    match value {
        crate::model::ModelType::OpenAi => api::ModelType::OpenAi,
        crate::model::ModelType::Anthropic => api::ModelType::Anthropic,
        crate::model::ModelType::Gemini => api::ModelType::Gemini,
    }
}

fn domain_model_type(value: api::ModelType) -> crate::model::ModelType {
    match value {
        api::ModelType::OpenAi => crate::model::ModelType::OpenAi,
        api::ModelType::Anthropic => crate::model::ModelType::Anthropic,
        api::ModelType::Gemini => crate::model::ModelType::Gemini,
    }
}

fn object_map(value: &Value) -> BTreeMap<String, Value> {
    value
        .as_object()
        .map(|object| {
            object
                .iter()
                .map(|(key, value)| (key.clone(), value.clone()))
                .collect()
        })
        .unwrap_or_default()
}

fn string_map(value: &Value) -> BTreeMap<String, String> {
    value
        .as_object()
        .map(|object| {
            object
                .iter()
                .filter_map(|(key, value)| {
                    value.as_str().map(|value| (key.clone(), value.to_owned()))
                })
                .collect()
        })
        .unwrap_or_default()
}

fn json_object(value: BTreeMap<String, Value>) -> Value {
    Value::Object(value.into_iter().collect::<Map<_, _>>())
}

fn string_object(value: BTreeMap<String, String>) -> Value {
    Value::Object(
        value
            .into_iter()
            .map(|(name, value)| (name, Value::String(value)))
            .collect(),
    )
}

pub(super) fn overview(value: Overview) -> api::Overview {
    api::Overview {
        cursor_messages: None,
        latest_calls: None,
        metrics: api::OverviewMetrics {
            llm_calls: value.metrics.llm_calls,
            successful_calls: value.metrics.successful_calls,
            failed_calls: value.metrics.failed_calls,
            token_usage: value.metrics.token_usage,
            prompt_tokens: value.metrics.prompt_tokens,
            input_tokens: value.metrics.input_tokens,
            cache_read_tokens: value.metrics.cache_read_tokens,
            cache_write_tokens: value.metrics.cache_write_tokens,
            output_tokens: value.metrics.output_tokens,
        },
        token_usage_granularity: match value.token_usage_granularity {
            TokenUsageGranularity::Minute => api::TokenUsageGranularity::Minute,
            TokenUsageGranularity::Hour => api::TokenUsageGranularity::Hour,
            TokenUsageGranularity::Day => api::TokenUsageGranularity::Day,
        },
        token_usage_series: value
            .token_usage_series
            .into_iter()
            .map(|bucket| api::OverviewTokenUsageBucket {
                bucket_start_ms: bucket.bucket_start_ms,
                input_tokens: bucket.input_tokens,
                cache_read_tokens: bucket.cache_read_tokens,
                cache_write_tokens: bucket.cache_write_tokens,
                output_tokens: bucket.output_tokens,
            })
            .collect(),
        observed_models: value
            .observed_models
            .into_iter()
            .map(|model| api::OverviewObservedModel {
                model_hash: model.model_hash,
                model_id: model.model_id,
                display_name: model.display_name,
                provider_type: model.provider_type,
                provider_url: model.provider_url,
                test_only: model.test_only,
            })
            .collect(),
    }
}

pub(super) fn harness_status(
    status: CursorHarnessStatus,
    public_tab_outage_count: u64,
) -> api::CursorHarnessStatus {
    api::CursorHarnessStatus {
        platform: status.platform.to_owned(),
        cursor_version: status.cursor_version,
        compatibility: match status.compatibility {
            CursorCompatibility::InRange => api::CursorCompatibility::InRange,
            CursorCompatibility::Older => api::CursorCompatibility::Older,
            CursorCompatibility::Newer => api::CursorCompatibility::Newer,
            CursorCompatibility::Unknown => api::CursorCompatibility::Unknown,
        },
        compatibility_min_version: Some(status.compatibility_min_version),
        compatibility_max_version: Some(status.compatibility_max_version),
        ca: match status.ca {
            CaState::Missing => api::CaState::Missing,
            CaState::Untrusted => api::CaState::Untrusted,
            CaState::Ready => api::CaState::Ready,
            CaState::Invalid => api::CaState::Invalid,
        },
        configured_models: status.configured_models,
        enabled_models: status.enabled_models,
        integration: match status.integration {
            IntegrationState::Disabled => api::IntegrationState::Disabled,
            IntegrationState::Enabling => api::IntegrationState::Enabling,
            IntegrationState::Enabled => api::IntegrationState::Enabled,
            IntegrationState::Disabling => api::IntegrationState::Disabling,
            IntegrationState::Degraded => api::IntegrationState::Degraded,
        },
        settings_applied: status.settings_applied,
        auto_update_enabled: status.auto_update_enabled,
        official_models: status.official_models,
        http2_preferred: status.http2_preferred,
        http1_fallback: status.http1_fallback,
        last_agent_http_version: status.last_agent_http_version,
        agent_busy: status.agent_busy,
        molten_relay_enabled: status.molten_relay_enabled,
        molten_relay_configured: status.molten_relay_configured,
        molten_relay_state: match status.molten_relay_state {
            MoltenRelayState::Disabled => api::MoltenRelayState::Disabled,
            MoltenRelayState::PendingTakeover => api::MoltenRelayState::PendingTakeover,
            MoltenRelayState::Applied => api::MoltenRelayState::Applied,
            MoltenRelayState::Outdated => api::MoltenRelayState::Outdated,
            MoltenRelayState::NativeSupported => api::MoltenRelayState::NativeSupported,
            MoltenRelayState::NotInstalled => api::MoltenRelayState::NotInstalled,
            MoltenRelayState::PermissionDenied => api::MoltenRelayState::PermissionDenied,
            MoltenRelayState::UnsupportedBundle => api::MoltenRelayState::UnsupportedBundle,
        },
        proxy_url: status.proxy_url,
        ca_install_command: status.ca_install_command,
        cursor_running: status.cursor_running,
        proxy_restart_required: status.proxy_restart_required,
        public_tab_outage_count,
        account_mode: match status.account_mode {
            CursorAccountMode::Real => api::CursorAccountMode::Real,
            CursorAccountMode::Virtual => api::CursorAccountMode::Virtual,
            CursorAccountMode::SignedOut => api::CursorAccountMode::SignedOut,
        },
        account_email: status.account_email,
        has_real_account_backup: status.has_real_account_backup,
    }
}

pub(super) fn domain_switch_cursor_account_target(
    value: api::SwitchCursorAccountTarget,
) -> SwitchCursorAccountTarget {
    match value {
        api::SwitchCursorAccountTarget::Real => SwitchCursorAccountTarget::Real,
        api::SwitchCursorAccountTarget::Virtual => SwitchCursorAccountTarget::Virtual,
    }
}

pub(super) fn selftest_report(report: SelfTestReport) -> api::CursorSelfTestReport {
    api::CursorSelfTestReport {
        passed: report.passed,
        full_cursor_roundtrip: report.full_cursor_roundtrip,
        model_id: report.model_id,
        paid_model_test: report.paid_model_test,
        checks: report
            .checks
            .into_iter()
            .map(|check| api::CursorSelfTestCheck {
                layer: check.layer.to_owned(),
                status: match check.status {
                    CheckStatus::Passed => api::SelfTestCheckStatus::Passed,
                    CheckStatus::Failed => api::SelfTestCheckStatus::Failed,
                    CheckStatus::Skipped => api::SelfTestCheckStatus::Skipped,
                },
                code: check.code.to_owned(),
                duration_ms: check.duration_ms,
                http_status: check.http_status,
            })
            .collect(),
    }
}

pub(super) fn linux_ca_status(status: LinuxCaTrustStatus) -> api::LinuxCaTrustStatus {
    api::LinuxCaTrustStatus {
        supported: status.supported,
        argv_path: status.argv_path.map(|path| path.display().to_string()),
        authority_configured: status.authority_configured,
        nss_available: status.nss_available,
        nss_trusted: status.nss_trusted,
        nss_note: status.nss_note,
        system_trusted: status.system_trusted,
    }
}

pub(super) fn run_mode_settings(value: RunModeSettings) -> api::RunModeSettings {
    api::RunModeSettings {
        run_mode: run_mode(value.run_mode),
        active_run_mode: run_mode(value.active_run_mode),
        restart_required: value.restart_required,
    }
}

fn run_mode(value: crate::config::RunMode) -> api::RunMode {
    match value {
        crate::config::RunMode::Standard => api::RunMode::Standard,
        crate::config::RunMode::Lite => api::RunMode::Lite,
    }
}

pub(super) fn domain_run_mode(value: api::RunMode) -> crate::config::RunMode {
    match value {
        api::RunMode::Standard => crate::config::RunMode::Standard,
        api::RunMode::Lite => crate::config::RunMode::Lite,
    }
}

pub(super) fn proxy_settings(value: ProxySettings) -> api::ProxySettings {
    api::ProxySettings {
        mode: match value.mode {
            ProxyMode::Default => api::ProxyMode::Default,
            ProxyMode::Custom => api::ProxyMode::Custom,
        },
        address: value.address,
        auth_enabled: value.auth_enabled,
        username: value.username,
        has_secret: value.has_password,
    }
}

pub(super) fn domain_proxy_mode(value: api::ProxyMode) -> ProxyMode {
    match value {
        api::ProxyMode::Default => ProxyMode::Default,
        api::ProxyMode::Custom => ProxyMode::Custom,
    }
}

pub(super) fn default_headers_provider_scope(
    value: DefaultHeadersProviderScope,
) -> api::DefaultHeadersProviderScope {
    match value {
        DefaultHeadersProviderScope::CustomOnly => api::DefaultHeadersProviderScope::CustomOnly,
        DefaultHeadersProviderScope::PluginOnly => api::DefaultHeadersProviderScope::PluginOnly,
        DefaultHeadersProviderScope::All => api::DefaultHeadersProviderScope::All,
        DefaultHeadersProviderScope::None => api::DefaultHeadersProviderScope::None,
    }
}

pub(super) fn domain_default_headers_provider_scope(
    value: api::DefaultHeadersProviderScope,
) -> DefaultHeadersProviderScope {
    match value {
        api::DefaultHeadersProviderScope::CustomOnly => DefaultHeadersProviderScope::CustomOnly,
        api::DefaultHeadersProviderScope::PluginOnly => DefaultHeadersProviderScope::PluginOnly,
        api::DefaultHeadersProviderScope::All => DefaultHeadersProviderScope::All,
        api::DefaultHeadersProviderScope::None => DefaultHeadersProviderScope::None,
    }
}

pub(super) fn tab_settings(value: TabSettings) -> api::TabSettings {
    api::TabSettings {
        mode: match value.mode {
            TabMode::Public => api::TabMode::Public,
            TabMode::Direct => api::TabMode::Direct,
            TabMode::Custom => api::TabMode::Custom,
        },
        address: value.address,
    }
}

pub(super) fn domain_tab_mode(value: api::TabMode) -> TabMode {
    match value {
        api::TabMode::Public => TabMode::Public,
        api::TabMode::Direct => TabMode::Direct,
        api::TabMode::Custom => TabMode::Custom,
    }
}

pub(super) fn commit_locale(value: CommitPromptLocale) -> api::CommitPromptLocale {
    match value {
        CommitPromptLocale::ZhCn => api::CommitPromptLocale::ZhCn,
        CommitPromptLocale::EnUs => api::CommitPromptLocale::EnUs,
    }
}

pub(super) fn domain_commit_locale(value: api::CommitPromptLocale) -> CommitPromptLocale {
    match value {
        api::CommitPromptLocale::ZhCn => CommitPromptLocale::ZhCn,
        api::CommitPromptLocale::EnUs => CommitPromptLocale::EnUs,
    }
}

pub(super) fn quota_status(value: QuotaStatus) -> api::QuotaStatus {
    api::QuotaStatus {
        enabled: value.enabled,
        configured_limit_bytes: value.configured_limit_bytes,
        limit_bytes: value.limit_bytes,
        used_bytes: value.used_bytes,
        object_bytes: value.object_bytes,
        cache_bytes: value.cache_bytes,
        database_bytes: value.database_bytes,
        local_models_bytes: value.local_models_bytes,
        plugins_bytes: value.plugins_bytes,
        logs_bytes: value.logs_bytes,
        config_bytes: value.config_bytes,
        reclaimable_bytes: value.reclaimable_bytes,
        free_bytes: value.free_bytes,
        suggested_limit_bytes: value.suggested_limit_bytes,
        level: match value.level {
            QuotaLevel::Normal => api::QuotaLevel::Normal,
            QuotaLevel::Elevated => api::QuotaLevel::Elevated,
            QuotaLevel::High => api::QuotaLevel::High,
            QuotaLevel::Critical => api::QuotaLevel::Critical,
        },
    }
}

pub(super) fn storage_report(value: StorageReport) -> api::StorageReport {
    api::StorageReport {
        file_bytes: value.file_bytes,
        database_bytes: value.database_bytes,
        wal_bytes: value.wal_bytes,
        shm_bytes: value.shm_bytes,
        page_size: value.page_size,
        page_count: value.page_count,
        freelist_count: value.freelist_count,
        auto_vacuum: value.auto_vacuum,
    }
}

pub(super) fn table_usage(value: TableUsageReport) -> api::StorageTableUsage {
    match value {
        TableUsageReport::Ready { tables } => api::StorageTableUsage::Ready {
            tables: tables
                .into_iter()
                .map(|item| api::StorageTableItem {
                    name: item.name,
                    bytes: item.bytes,
                })
                .collect(),
        },
        TableUsageReport::TooLarge {
            page_count,
            page_bytes,
        } => api::StorageTableUsage::TooLarge {
            page_count,
            page_bytes,
        },
        TableUsageReport::Unsupported => api::StorageTableUsage::Unsupported,
    }
}

pub(super) fn statistics_storage(
    value: crate::storage::StatisticsStorage,
) -> api::StatisticsStorage {
    api::StatisticsStorage {
        call_count: value.call_count,
        trace_count: value.trace_count,
        detailed_call_count: value.detailed_call_count,
        detail_bytes: value.detail_bytes,
        trace_artifact_bytes: value.trace_artifact_bytes,
    }
}

pub(super) fn storage_conversation(value: ConversationUsage) -> api::StorageConversation {
    api::StorageConversation {
        conversation_id: value.conversation_id,
        active_run_id: value.active_run_id,
        pinned: value.pinned,
        message_count: value.message_count,
        payload_bytes: value.payload_bytes,
        attachment_bytes: value.attachment_bytes,
        run_count: value.run_count,
        last_active_ms: value.last_active_ms,
        preview: value.preview,
        workspace_name: value.workspace_name,
    }
}

pub(super) fn storage_conversation_preview(
    value: crate::storage::ConversationPreview,
) -> api::StorageConversationPreview {
    api::StorageConversationPreview {
        conversation_id: value.conversation_id,
        active_run_id: value.active_run_id,
        pinned: value.pinned,
        message_count: value.message_count,
        payload_bytes: value.payload_bytes,
        attachment_bytes: value.attachment_bytes,
        run_count: value.run_count,
        last_active_ms: value.last_active_ms,
        workspace_name: value.workspace_name,
        workspace_path: value.workspace_path,
        total_checkpoint_messages: value.total_checkpoint_messages,
        messages: value
            .messages
            .into_iter()
            .map(|msg| api::StorageConversationPreviewMessage {
                role: msg.role,
                text: msg.text,
                tool_call_count: msg.tool_call_count,
                image_count: msg.image_count,
                image_bytes: msg.image_bytes,
                truncated_text: msg.truncated_text,
            })
            .collect(),
    }
}

pub(super) fn domain_prune_mode(value: api::StoragePruneMode) -> PruneMode {
    match value {
        api::StoragePruneMode::Delete => PruneMode::Delete,
        api::StoragePruneMode::Truncate => PruneMode::Truncate,
    }
}

pub(super) fn prune_outcome(value: PruneOutcome) -> api::StoragePruneOutcome {
    api::StoragePruneOutcome {
        conversation_id: value.conversation_id,
        disposition: match value.disposition {
            PruneDisposition::Deleted => api::StoragePruneDisposition::Deleted,
            PruneDisposition::Truncated => api::StoragePruneDisposition::Truncated,
            PruneDisposition::SkippedActiveRun => api::StoragePruneDisposition::SkippedActiveRun,
            PruneDisposition::SkippedNotExpired => api::StoragePruneDisposition::SkippedNotExpired,
            PruneDisposition::SkippedPendingToolRound => {
                api::StoragePruneDisposition::SkippedPendingToolRound
            }
            PruneDisposition::SkippedMissingBlob => {
                api::StoragePruneDisposition::SkippedMissingBlob
            }
            PruneDisposition::SkippedUnreadable => api::StoragePruneDisposition::SkippedUnreadable,
            PruneDisposition::SkippedMissing => api::StoragePruneDisposition::SkippedMissing,
        },
        removed_messages: value.removed_messages,
        removed_checkpoints: value.removed_checkpoints,
        removed_runs: value.removed_runs,
        removed_objects: value.removed_objects,
    }
}

pub(super) fn maintenance_status(value: MaintenanceStatus) -> api::StorageMaintenanceStatus {
    api::StorageMaintenanceStatus {
        auto_vacuum: value.auto_vacuum,
        removed_objects: value.objects.removed_objects,
        removed_object_bytes: value.objects.removed_bytes,
        page_count_before: value.page_count_before,
        page_count_after: value.page_count_after,
        freelist_before: value.freelist_before,
        freelist_after: value.freelist_after,
        vacuum_skipped: value.vacuum_skipped.map(|skip| match skip {
            VacuumSkip::DiskSpace {
                required_bytes,
                available_bytes,
            } => api::StorageVacuumSkip::DiskSpace {
                required_bytes,
                available_bytes,
            },
            VacuumSkip::NotRequested => api::StorageVacuumSkip::NotRequested,
        }),
    }
}

pub(super) fn domain_job_kind(value: api::StorageJobKind) -> StorageJobKind {
    match value {
        api::StorageJobKind::Cleanup => StorageJobKind::Cleanup,
        api::StorageJobKind::Maintain => StorageJobKind::Maintain,
        api::StorageJobKind::Verify => StorageJobKind::Verify,
        api::StorageJobKind::ResetRuntime => StorageJobKind::ResetRuntime,
    }
}

pub(super) fn storage_job(value: StorageJob) -> api::StorageJob {
    api::StorageJob {
        job_id: value.job_id,
        kind: match value.kind {
            StorageJobKind::Cleanup => api::StorageJobKind::Cleanup,
            StorageJobKind::Maintain => api::StorageJobKind::Maintain,
            StorageJobKind::Verify => api::StorageJobKind::Verify,
            StorageJobKind::ResetRuntime => api::StorageJobKind::ResetRuntime,
        },
        status: match value.status {
            StorageJobStatus::Pending => api::StorageJobStatus::Pending,
            StorageJobStatus::Running => api::StorageJobStatus::Running,
            StorageJobStatus::Succeeded => api::StorageJobStatus::Succeeded,
            StorageJobStatus::Failed => api::StorageJobStatus::Failed,
            StorageJobStatus::Cancelled => api::StorageJobStatus::Cancelled,
        },
        progress_percent: value.progress_percent,
        summary: value.summary,
        result_json: value.result_json,
        error_message: value.error_message,
        created_at_ms: value.created_at_ms,
        started_at_ms: value.started_at_ms,
        finished_at_ms: value.finished_at_ms,
    }
}

pub(super) fn storage_event(value: StorageAuditEvent) -> api::StorageAuditEvent {
    api::StorageAuditEvent {
        event_id: value.event_id,
        at_ms: value.at_ms,
        trigger: value.trigger,
        action: value.action,
        category: value.category,
        bytes: value.bytes,
        detail: value.detail,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::OPENAI_RESPONSES_ENDPOINT;

    fn input() -> api::ModelInput {
        api::ModelInput {
            sort_order: 1,
            display_name: "Example".into(),
            group_name: None,
            visible_clients: None,
            model_type: api::ModelType::OpenAi,
            base_url: "https://example.com/v1".into(),
            use_full_url: false,
            credential: api::CredentialMutation::Replace {
                value: "secret".into(),
            },
            tooltip_data: "tooltip".into(),
            model_id: "gpt-test".into(),
            reasoning_effort: None,
            supported_reasoning_levels: None,
            openai_endpoint: OPENAI_RESPONSES_ENDPOINT.into(),
            openai_extra_params_enabled: false,
            openai_extra_params: BTreeMap::new(),
            custom_headers_enabled: true,
            custom_headers: BTreeMap::from([("x-test".into(), "value".into())]),
            anthropic_extra_params_enabled: false,
            anthropic_extra_params: BTreeMap::new(),
            context_window_tokens: Some(1000),
            max_completion_tokens: None,
            anthropic_max_tokens: None,
            anthropic_thinking_effort: None,
            thinking_budget_tokens: None,
            preset_context: None,
            preset_effort: None,
            preset_fast: None,
        }
    }

    #[test]
    fn credential_mutations_map_to_the_legacy_write_shape() {
        let mut request = input();
        let keep = model_input(api::ModelInput {
            credential: api::CredentialMutation::Keep,
            ..request.clone()
        });
        assert!(keep.api_key.is_none() && !keep.clear_credential);

        request.credential = api::CredentialMutation::Clear;
        let clear = model_input(request.clone());
        assert_eq!(clear.api_key.as_deref(), Some(""));
        assert!(clear.clear_credential);

        request.credential = api::CredentialMutation::Replace {
            value: "new".into(),
        };
        let replace = model_input(request);
        assert_eq!(replace.api_key.as_deref(), Some("new"));
        assert!(!replace.clear_credential);
    }

    #[test]
    fn model_reads_never_contain_a_credential() {
        let config = ModelConfig {
            id: "model-id".into(),
            provider_id: "provider-id".into(),
            sort_order: 0,
            display_name: "Example".into(),
            group_name: None,
            provider_icon: String::new(),
            visible_clients: api::HarnessClient::all(),
            model_type: crate::model::ModelType::OpenAi,
            base_url: "https://example.com/v1".into(),
            use_full_url: false,
            has_secret: true,
            tooltip_data: "tooltip".into(),
            model_id: "gpt-test".into(),
            reasoning_effort: None,
            openai_endpoint: OPENAI_RESPONSES_ENDPOINT.into(),
            openai_extra_params_enabled: false,
            openai_extra_params: serde_json::json!({}),
            custom_headers_enabled: false,
            custom_headers: serde_json::json!({}),
            anthropic_extra_params_enabled: false,
            anthropic_extra_params: serde_json::json!({}),
            context_window_tokens: None,
            max_completion_tokens: None,
            anthropic_max_tokens: None,
            anthropic_thinking_effort: None,
            thinking_budget_tokens: None,
            preset_context: None,
            preset_effort: None,
            preset_fast: None,
            created_at_ms: 10,
            updated_at_ms: 10,
        };
        let value = serde_json::to_value(model(&config)).unwrap();
        let text = value.to_string();
        // `has_secret` is a boolean flag, never a reference or a value.
        assert!(!text.contains("api_key"), "{text}");
        assert!(!text.contains("secret_ref"), "{text}");
        assert!(!text.contains("\"secret\""), "{text}");
        assert_eq!(value["has_secret"], true);
    }
}
