//! Publishes the configured model catalog to Cursor.
use axum::{
    body::{Body, Bytes},
    extract::{Extension, State},
    http::{header, HeaderValue, Request, Response, StatusCode},
};
use bytes::{BufMut, BytesMut};
use control_api::CursorOfficialModels;
use prost::{
    encoding::{decode_key, skip_field, DecodeContext},
    Message,
};

use crate::{
    api::cursor::proxy::{self, CursorProxy},
    cursor::{protocol::proto::agent::v1 as agent, transport::TransportRegistry},
    model::{format_token_count, parse_token_count, ModelConfig},
    plugin::{
        agent::{cursor::Choice, Kind},
        PluginModelDescriptor,
    },
    Error, Result,
};

#[derive(Clone, PartialEq, Message)]
struct AvailableModelsAddition {
    #[prost(string, repeated, tag = "1")]
    model_names: Vec<String>,
    #[prost(message, repeated, tag = "2")]
    models: Vec<AvailableModel>,
    #[prost(bool, tag = "11")]
    use_model_parameters: bool,
    #[prost(message, optional, tag = "15")]
    display_configuration: Option<PickerDisplay>,
}

// AvailableModelsResponse.ModelPickerDisplayConfiguration. Auto has its own
// view and a separate entry point in the named-model list.
#[derive(Clone, PartialEq, Message)]
struct PickerDisplay {
    #[prost(message, optional, tag = "1")]
    routed_model_view_config: Option<RoutedView>,
    #[prost(message, optional, tag = "2")]
    named_models_view_config: Option<NamedView>,
}

#[derive(Clone, PartialEq, Message)]
struct RoutedView {
    #[prost(bool, tag = "5")]
    hide_routed_model_view: bool,
}

#[derive(Clone, PartialEq, Message)]
struct NamedView {
    #[prost(message, optional, tag = "3")]
    named_view_to_routed_model_view_no_button: Option<()>,
}

impl PickerDisplay {
    fn named_only() -> Self {
        Self {
            routed_model_view_config: Some(RoutedView {
                hide_routed_model_view: true,
            }),
            named_models_view_config: Some(NamedView {
                named_view_to_routed_model_view_no_button: Some(()),
            }),
        }
    }
}

#[derive(Clone, PartialEq, Message)]
struct AvailableModel {
    #[prost(string, tag = "1")]
    name: String,
    #[prost(bool, tag = "2")]
    default_on: bool,
    #[prost(bool, optional, tag = "5")]
    supports_agent: Option<bool>,
    #[prost(int32, optional, tag = "6")]
    degradation_status: Option<i32>,
    #[prost(message, optional, tag = "8")]
    tooltip_data: Option<TooltipData>,
    #[prost(bool, optional, tag = "9")]
    supports_thinking: Option<bool>,
    #[prost(bool, optional, tag = "10")]
    supports_images: Option<bool>,
    #[prost(bool, optional, tag = "14")]
    supports_max_mode: Option<bool>,
    #[prost(string, optional, tag = "17")]
    client_display_name: Option<String>,
    #[prost(string, optional, tag = "18")]
    server_model_name: Option<String>,
    #[prost(bool, optional, tag = "19")]
    supports_non_max_mode: Option<bool>,
    #[prost(message, optional, tag = "20")]
    tooltip_data_for_max_mode: Option<TooltipData>,
    #[prost(bool, optional, tag = "21")]
    is_recommended_for_background_composer: Option<bool>,
    #[prost(bool, optional, tag = "22")]
    supports_plan_mode: Option<bool>,
    #[prost(string, optional, tag = "24")]
    inputbox_short_model_name: Option<String>,
    #[prost(bool, optional, tag = "25")]
    supports_sandboxing: Option<bool>,
    #[prost(bool, optional, tag = "26")]
    supports_cmd_k: Option<bool>,
    #[prost(message, repeated, tag = "29")]
    parameter_definitions: Vec<ModelParameterDefinition>,
    #[prost(message, repeated, tag = "30")]
    variants: Vec<ModelVariant>,
    #[prost(string, repeated, tag = "36")]
    legacy_slugs: Vec<String>,
    #[prost(int32, optional, tag = "38")]
    named_model_section_index: Option<i32>,
    #[prost(string, optional, tag = "41")]
    vendor_name: Option<String>,
    #[prost(message, optional, tag = "42")]
    vendor: Option<AvailableModelVendor>,
    #[prost(message, repeated, tag = "48")]
    model_picker_badges: Vec<ModelPickerBadge>,
}

#[derive(Clone, PartialEq, Message)]
struct TooltipData {
    #[prost(string, optional, tag = "7")]
    markdown_content: Option<String>,
}

#[derive(Clone, PartialEq, Message)]
struct ModelParameterDefinition {
    #[prost(string, tag = "1")]
    id: String,
    #[prost(string, tag = "2")]
    name: String,
    #[prost(string, optional, tag = "3")]
    markdown_tooltip: Option<String>,
    #[prost(message, optional, tag = "4")]
    parameter_type: Option<ModelParameterType>,
    #[prost(bool, optional, tag = "5")]
    is_cycleable_by_hotkey: Option<bool>,
}

#[derive(Clone, PartialEq, Message)]
struct ModelParameterType {
    #[prost(message, optional, tag = "1")]
    boolean_parameter: Option<BooleanParameter>,
    #[prost(message, optional, tag = "2")]
    enum_parameter: Option<EnumParameter>,
}

#[derive(Clone, PartialEq, Message)]
struct BooleanParameter {
    #[prost(message, repeated, tag = "1")]
    values: Vec<BooleanParameterValue>,
}

#[derive(Clone, PartialEq, Message)]
struct BooleanParameterValue {
    #[prost(string, tag = "1")]
    value: String,
    #[prost(string, optional, tag = "2")]
    display_name: Option<String>,
    #[prost(bool, optional, tag = "3")]
    increases_model_cost: Option<bool>,
}

#[derive(Clone, PartialEq, Message)]
struct EnumParameter {
    #[prost(message, repeated, tag = "1")]
    values: Vec<EnumParameterValue>,
}

#[derive(Clone, PartialEq, Message)]
struct EnumParameterValue {
    #[prost(string, tag = "1")]
    value: String,
    #[prost(string, optional, tag = "2")]
    display_name: Option<String>,
}

#[derive(Clone, PartialEq, Message)]
struct ModelVariant {
    #[prost(message, repeated, tag = "1")]
    parameter_values: Vec<ModelParameterValue>,
    #[prost(string, tag = "2")]
    display_name: String,
    #[prost(bool, tag = "3")]
    is_max_mode: bool,
    #[prost(bool, optional, tag = "4")]
    is_default_max_config: Option<bool>,
    #[prost(bool, optional, tag = "5")]
    is_default_non_max_config: Option<bool>,
    #[prost(message, optional, tag = "6")]
    tooltip_data: Option<TooltipData>,
    #[prost(string, optional, tag = "8")]
    display_name_outside_picker: Option<String>,
    #[prost(string, optional, tag = "9")]
    variant_string_representation: Option<String>,
    #[prost(string, optional, tag = "11")]
    legacy_slug: Option<String>,
}

#[derive(Clone, PartialEq, Message)]
struct ModelParameterValue {
    #[prost(string, tag = "1")]
    id: String,
    #[prost(string, tag = "2")]
    value: String,
}

#[derive(Clone, PartialEq, Message)]
struct ModelPickerBadge {
    #[prost(string, tag = "1")]
    label: String,
    #[prost(int32, tag = "2")]
    variant: i32,
    #[prost(bool, tag = "3")]
    dismiss_on_selection: bool,
}

#[derive(Clone, PartialEq, Message)]
struct AvailableModelVendor {
    #[prost(int32, tag = "1")]
    id: i32,
    #[prost(string, tag = "2")]
    display_name: String,
}

#[derive(Clone, PartialEq, Message)]
struct UsableModelsAddition {
    #[prost(message, repeated, tag = "1")]
    models: Vec<agent::ModelDetails>,
}

#[derive(Clone, PartialEq, Message)]
struct DefaultModelResponse {
    #[prost(string, tag = "1")]
    model: String,
    #[prost(string, tag = "2")]
    thinking_model: String,
    #[prost(bool, tag = "3")]
    max_mode: bool,
    #[prost(string, tag = "4")]
    next_default_set_date: String,
}

#[derive(Clone, PartialEq, Message)]
struct DefaultModelNudgeDataResponse {
    #[prost(string, tag = "1")]
    nudge_date: String,
    #[prost(bool, tag = "2")]
    should_default_switch_on_new_chat: bool,
    #[prost(string, repeated, tag = "3")]
    models_with_no_default_switch: Vec<String>,
    #[prost(string, tag = "4")]
    conversion_model_override: String,
}

const CLI_LOCAL_MODEL_API_KEY: &str = "crbyok-local";

const CONTEXTS: [(&str, &str); 5] = [
    ("200k", "200K"),
    ("356k", "356K"),
    ("500k", "500K"),
    ("800k", "800K"),
    ("1m", "1M"),
];
pub(crate) const EFFORTS: [(&str, &str); 5] = [
    ("low", "Low"),
    ("medium", "Medium"),
    ("high", "High"),
    ("xhigh", "Extra High"),
    ("max", "Max"),
];
pub(crate) const DEFAULT_EFFORT: &str = "high";
pub(crate) const DEFAULT_CONTEXT: &str = "200k";

pub(crate) fn context_options(context_window_tokens: Option<u64>) -> Vec<(String, String)> {
    let mut contexts = CONTEXTS
        .into_iter()
        .map(|(value, display_name)| (value.to_owned(), display_name.to_owned()))
        .collect::<Vec<_>>();
    if let Some(tokens) = context_window_tokens {
        let value = tokens.to_string();
        let duplicate = contexts
            .iter()
            .any(|(existing, _)| parse_token_count(existing) == Some(tokens));
        if !duplicate {
            contexts.push((value, format!("{} (Custom)", format_token_count(tokens))));
        }
    }
    contexts
}

pub async fn available_models(
    State(registry): State<TransportRegistry>,
    Extension(proxy): Extension<CursorProxy>,
    request: Request<Body>,
) -> Result<Response<Body>> {
    let mut count = 0;
    let result = available_models_response(&registry, proxy, request, &mut count).await;
    registry.diagnostics.record(
        None,
        crate::cursor::diagnostics::Observation::Catalog {
            rpc: "AvailableModels",
            models: result.as_ref().ok().map(|_| count),
        },
    );
    result
}

async fn available_models_response(
    registry: &TransportRegistry,
    proxy: CursorProxy,
    request: Request<Body>,
    count: &mut usize,
) -> Result<Response<Body>> {
    let (models, plugin_models, capabilities) = visible_catalog(registry).await?;
    let acp = acp_models(registry).await;
    *count = models.len() + plugin_models.len() + acp.len();
    let duplicates = duplicate_display_names(&models, &plugin_models);
    let mode = registry.store().cursor_official_models().await?;
    tracing::info!(
        model_count = models.len(),
        plugin_model_count = plugin_models.len(),
        ?mode,
        "Cursor AvailableModels"
    );
    let mut available_models = models
        .iter()
        .map(|model| {
            let caps = capabilities.get(&model.id);
            let mut available = available_model_with_duplicates(
                model,
                &duplicates,
                caps.map(|c| c.levels.as_slice()),
            );
            if caps.is_some_and(|c| c.images) {
                available.supports_images = Some(true);
            }
            available
        })
        .collect::<Vec<_>>();
    available_models.extend(
        plugin_models
            .iter()
            .map(|model| available_plugin_model_with_duplicates(model, &duplicates)),
    );
    available_models.extend(acp.iter().map(available_acp));
    let local = AvailableModelsAddition {
        model_names: models
            .iter()
            .map(|model| model.id.clone())
            .chain(plugin_models.iter().map(|model| model.id.clone()))
            .chain(acp.iter().map(|model| model.id.clone()))
            .collect(),
        models: available_models,
        use_model_parameters: mode == CursorOfficialModels::HideAll
            || acp.iter().any(|choice| !choice.levels.is_empty()),
        display_configuration: matches!(
            mode,
            CursorOfficialModels::HideAuto | CursorOfficialModels::HideAll
        )
        .then(PickerDisplay::named_only),
    }
    .encode_to_vec();
    if mode == CursorOfficialModels::HideAll {
        return Ok(local_response(local));
    }
    match proxy::forward_buffered(&proxy, request).await {
        Ok(upstream) => {
            if upstream.status.is_success() {
                if let Ok((_, bytes)) = unary_payload(&upstream.body) {
                    if let Ok(list) = AvailableModelsAddition::decode(bytes) {
                        registry.record_catalog(
                            false,
                            list.model_names.into_iter().chain(
                                list.models.into_iter().flat_map(|m| {
                                    [m.name, m.server_model_name.unwrap_or_default()]
                                }),
                            ),
                        );
                    }
                }
            }
            merge_response(upstream, local, Catalog::Available, mode)
        }
        Err(error) => {
            tracing::warn!(%error, "Cursor AvailableModels upstream unavailable; using local catalog");
            Ok(local_response(local))
        }
    }
}

pub async fn usable_models(
    State(registry): State<TransportRegistry>,
    Extension(proxy): Extension<CursorProxy>,
    request: Request<Body>,
) -> Result<Response<Body>> {
    let mut count = 0;
    let result = usable_models_response(&registry, proxy, request, &mut count).await;
    registry.diagnostics.record(
        None,
        crate::cursor::diagnostics::Observation::Catalog {
            rpc: "GetUsableModels",
            models: result.as_ref().ok().map(|_| count),
        },
    );
    result
}

async fn usable_models_response(
    registry: &TransportRegistry,
    proxy: CursorProxy,
    request: Request<Body>,
    count: &mut usize,
) -> Result<Response<Body>> {
    let (models, plugin_models, _) = visible_catalog(registry).await?;
    let acp = acp_models(registry).await;
    *count = models.len() + plugin_models.len() + acp.len();
    let duplicates = duplicate_display_names(&models, &plugin_models);
    let mode = registry.store().cursor_official_models().await?;
    tracing::info!(
        model_count = models.len(),
        plugin_model_count = plugin_models.len(),
        ?mode,
        "Cursor GetUsableModels"
    );
    let local = UsableModelsAddition {
        models: models
            .iter()
            .map(|model| usable_model_with_duplicates(model, &duplicates))
            .chain(
                plugin_models
                    .iter()
                    .map(|model| usable_plugin_model_with_duplicates(model, &duplicates)),
            )
            .chain(acp.iter().map(usable_acp))
            .collect(),
    }
    .encode_to_vec();
    if mode == CursorOfficialModels::HideAll {
        return Ok(local_response(local));
    }
    match proxy::forward_buffered(&proxy, request).await {
        Ok(upstream) => {
            if upstream.status.is_success() {
                if let Ok((_, bytes)) = unary_payload(&upstream.body) {
                    if let Ok(list) = UsableModelsAddition::decode(bytes) {
                        registry.record_catalog(true, list.models.into_iter().map(|m| m.model_id));
                    }
                }
            }
            merge_response(upstream, local, Catalog::Usable, mode)
        }
        Err(error) => {
            tracing::warn!(%error, "Cursor GetUsableModels upstream unavailable; using local catalog");
            Ok(local_response(local))
        }
    }
}

pub async fn default_model_for_cli(
    State(registry): State<TransportRegistry>,
) -> Result<Response<Body>> {
    let (models, plugin_models, _) = visible_catalog(&registry).await?;
    Ok(local_response(
        agent::GetDefaultModelForCliResponse {
            model: default_model_details(&models, &plugin_models),
        }
        .encode_to_vec(),
    ))
}

pub async fn default_model(State(registry): State<TransportRegistry>) -> Result<Response<Body>> {
    let (models, plugin_models, _) = visible_catalog(&registry).await?;
    Ok(local_response(
        default_model_response(&models, &plugin_models).encode_to_vec(),
    ))
}

pub async fn default_model_nudge(
    State(registry): State<TransportRegistry>,
) -> Result<Response<Body>> {
    let (models, plugin_models, _) = visible_catalog(&registry).await?;
    Ok(local_response(
        default_model_nudge_response(&models, &plugin_models).encode_to_vec(),
    ))
}

// Separate from provider descriptors: ACP is never a default model, API
// credential, routing group member or an inference target for other clients.
async fn acp_models(registry: &TransportRegistry) -> Vec<Choice> {
    let Some(plugins) = registry.plugins() else {
        return Vec::new();
    };
    let read = |kind| async move {
        match plugins.cursor_agent(kind).await {
            Some(cursor) => cursor.models().await,
            None => vec![],
        }
    };
    let (mut choices, codex) = tokio::join!(read(Kind::Antigravity), read(Kind::Codex));
    choices.extend(codex);
    choices
}

fn effort_parameter(levels: &[(&str, &str)]) -> ModelParameterDefinition {
    ModelParameterDefinition {
        id: "reasoning".into(),
        name: "Effort".into(),
        markdown_tooltip: Some("Effort the model uses to generate its response.".into()),
        parameter_type: Some(ModelParameterType {
            boolean_parameter: None,
            enum_parameter: Some(EnumParameter {
                values: levels
                    .iter()
                    .copied()
                    .map(|(value, display_name)| EnumParameterValue {
                        value: value.into(),
                        display_name: Some(display_name.into()),
                    })
                    .collect(),
            }),
        }),
        is_cycleable_by_hotkey: Some(true),
    }
}

fn available_acp(model: &Choice) -> AvailableModel {
    let codex = model.id.starts_with(Kind::Codex.prefix());
    let badge = if codex { "App Server" } else { "ACP" };
    let levels: Vec<_> = model
        .levels
        .iter()
        .map(|(id, name)| (id.as_str(), name.as_str()))
        .collect();
    let default = levels
        .iter()
        .position(|(id, _)| Some(*id) == model.effort.as_deref())
        .unwrap_or(0);
    let variants = if levels.is_empty() {
        vec![ModelVariant {
            display_name: escape_html(&model.name),
            display_name_outside_picker: Some(model.name.clone()),
            variant_string_representation: Some(model.id.clone()),
            is_default_non_max_config: Some(true),
            ..Default::default()
        }]
    } else {
        levels
            .iter()
            .enumerate()
            .map(|(idx, (id, label))| {
                let name = format!("{} · {label}", model.name);
                ModelVariant {
                    display_name: escape_html(&name),
                    display_name_outside_picker: Some(name),
                    parameter_values: vec![ModelParameterValue {
                        id: "reasoning".into(),
                        value: (*id).into(),
                    }],
                    variant_string_representation: Some(format!("{}[reasoning={id}]", model.id)),
                    is_default_non_max_config: (idx == default).then_some(true),
                    ..Default::default()
                }
            })
            .collect()
    };
    AvailableModel {
        name: model.id.clone(),
        server_model_name: Some(model.id.clone()),
        client_display_name: Some(settings_display_name(&model.name, badge)),
        variants,
        parameter_definitions: (!levels.is_empty())
            .then(|| effort_parameter(&levels))
            .into_iter()
            .collect(),
        inputbox_short_model_name: Some(model.name.clone()),
        default_on: true,
        supports_agent: Some(true),
        supports_non_max_mode: Some(true),
        supports_max_mode: Some(false),
        supports_images: Some(false),
        supports_thinking: Some(!levels.is_empty()),
        supports_cmd_k: Some(false),
        supports_plan_mode: Some(false),
        degradation_status: Some(0),
        named_model_section_index: Some(1),
        tooltip_data: Some(TooltipData {
            markdown_content: Some(
                if codex {
                    "Codex App Server · Text, selected context and conversation history"
                } else {
                    "Antigravity CLI · ACP · Text, selected context and conversation history"
                }
                .into(),
            ),
        }),
        model_picker_badges: vec![ModelPickerBadge {
            label: badge.into(),
            variant: 1,
            dismiss_on_selection: false,
        }],
        ..Default::default()
    }
}

fn usable_acp(model: &Choice) -> agent::ModelDetails {
    agent::ModelDetails {
        model_id: model.id.clone(),
        display_model_id: model.id.clone(),
        display_name: model.name.clone(),
        display_name_short: model.name.clone(),
        thinking_details: (!model.levels.is_empty()).then(agent::ThinkingDetails::default),
        credentials: Some(cli_local_model_credentials()),
        ..Default::default()
    }
}

async fn visible_catalog(
    registry: &TransportRegistry,
) -> Result<(
    Vec<ModelConfig>,
    Vec<PluginModelDescriptor>,
    crate::provider::routing::Capabilities,
)> {
    let mut models: Vec<_> = registry
        .store()
        .models()
        .await?
        .into_iter()
        .filter(|model| model.visible_for(control_api::HarnessClient::Cursor))
        .collect();
    let (groups, capabilities, mut hidden) =
        crate::provider::routing::cursor_groups(registry.store(), registry.plugins()).await?;
    let mut plugins = configured_plugin_models(registry).await;
    for rule in registry.store().model_display().await?.items {
        if rule.client == control_api::HarnessClient::Cursor {
            if rule.shown {
                hidden.remove(&rule.model_id);
            } else {
                hidden.insert(rule.model_id);
            }
        }
    }
    models.retain(|m| !hidden.contains(&m.id));
    plugins.retain(|m| !hidden.contains(&m.id));
    models.extend(groups);
    Ok((models, plugins, capabilities))
}

async fn configured_plugin_models(registry: &TransportRegistry) -> Vec<PluginModelDescriptor> {
    match registry.plugins() {
        Some(plugins) => plugins
            .configured_models()
            .await
            .into_iter()
            .filter(|model| model.visible_for(control_api::HarnessClient::Cursor))
            .collect(),
        None => Vec::new(),
    }
}

fn default_model_details(
    models: &[ModelConfig],
    plugin_models: &[PluginModelDescriptor],
) -> Option<agent::ModelDetails> {
    models
        .first()
        .map(usable_model)
        .or_else(|| plugin_models.first().map(usable_plugin_model))
}

fn default_model_id<'a>(
    models: &'a [ModelConfig],
    plugin_models: &'a [PluginModelDescriptor],
) -> &'a str {
    models
        .first()
        .map(|model| model.id.as_str())
        .or_else(|| plugin_models.first().map(|model| model.id.as_str()))
        .unwrap_or_default()
}

fn default_model_response(
    models: &[ModelConfig],
    plugin_models: &[PluginModelDescriptor],
) -> DefaultModelResponse {
    let model = default_model_id(models, plugin_models).to_owned();
    DefaultModelResponse {
        thinking_model: model.clone(),
        model,
        max_mode: false,
        next_default_set_date: String::new(),
    }
}

fn default_model_nudge_response(
    models: &[ModelConfig],
    plugin_models: &[PluginModelDescriptor],
) -> DefaultModelNudgeDataResponse {
    DefaultModelNudgeDataResponse {
        nudge_date: "0".into(),
        should_default_switch_on_new_chat: false,
        models_with_no_default_switch: models
            .iter()
            .map(|model| model.id.clone())
            .chain(plugin_models.iter().map(|model| model.id.clone()))
            .collect(),
        conversion_model_override: String::new(),
    }
}

#[derive(Clone, Copy)]
enum Catalog {
    Available,
    Usable,
}

fn is_auto(id: &str) -> bool {
    matches!(id, "default" | "auto-smart") || id.eq_ignore_ascii_case("auto")
}

// Copy retained fields verbatim. Cursor sends additional model capabilities
// that our local catalog DTOs do not represent.
fn filter_official(
    mut payload: &[u8],
    catalog: Catalog,
    mode: CursorOfficialModels,
    out: &mut BytesMut,
) -> Result<()> {
    if mode == CursorOfficialModels::ShowAll {
        out.extend_from_slice(payload);
        return Ok(());
    }
    if mode == CursorOfficialModels::HideAll {
        return Ok(());
    }
    let auto_only = mode == CursorOfficialModels::AutoOnly;
    while !payload.is_empty() {
        let start = payload;
        let (tag, wire) = decode_key(&mut payload)?;
        skip_field(wire, tag, &mut payload, DecodeContext::default())?;
        let field = &start[..start.len() - payload.len()];
        let keep = match (catalog, tag) {
            (Catalog::Available, 1 | 2) => {
                let entry = AvailableModelsAddition::decode(field)?;
                let auto = entry.model_names.first().is_some_and(|id| is_auto(id))
                    || entry.models.first().is_some_and(|m| {
                        is_auto(&m.name) || m.server_model_name.as_deref().is_some_and(is_auto)
                    });
                auto == auto_only
            }
            (Catalog::Usable, 1) => {
                let entry = UsableModelsAddition::decode(field)?;
                entry
                    .models
                    .first()
                    .is_some_and(|m| is_auto(&m.model_id) || is_auto(&m.display_model_id))
                    == auto_only
            }
            // Replace both Auto controls together. Never merge them with a
            // conflicting upstream toggle, button or new-chat Auto nudge.
            (Catalog::Available, 15 | 21) => auto_only,
            // Feature defaults, fallbacks and experimental IDs can point to
            // entries removed from the picker.
            (Catalog::Available, 4..=10 | 16 | 19 | 20) => false,
            _ => true,
        };
        if keep {
            out.extend_from_slice(field);
        }
    }
    Ok(())
}

fn merge_response(
    upstream: proxy::BufferedResponse,
    extra: Vec<u8>,
    catalog: Catalog,
    mode: CursorOfficialModels,
) -> Result<Response<Body>> {
    if !upstream.status.is_success() {
        tracing::warn!(status = %upstream.status, "Cursor model catalog upstream rejected request; using local catalog");
        return Ok(local_response(extra));
    }
    let (framed, payload) = unary_payload(&upstream.body)?;
    let mut merged = BytesMut::with_capacity(5 + payload.len() + extra.len());
    if framed {
        merged.put_slice(&[0; 5]);
    }
    if let Err(error) = filter_official(payload, catalog, mode, &mut merged) {
        tracing::warn!(%error, "Invalid Cursor model catalog; using local catalog");
        return Ok(local_response(extra));
    }
    merged.extend_from_slice(&extra);
    if framed {
        let size = (merged.len() - 5) as u32;
        merged[1..5].copy_from_slice(&size.to_be_bytes());
    }
    Ok(upstream.with_body(merged.freeze()))
}

fn local_response(body: Vec<u8>) -> Response<Body> {
    let mut response = Response::new(Body::from(body));
    *response.status_mut() = StatusCode::OK;
    response.headers_mut().insert(
        header::CONTENT_TYPE,
        HeaderValue::from_static("application/proto"),
    );
    response
}

fn unary_payload(body: &Bytes) -> Result<(bool, &[u8])> {
    if body.len() < 5 {
        return Ok((false, body));
    }
    let flags = body[0];
    let length = u32::from_be_bytes([body[1], body[2], body[3], body[4]]) as usize;
    if length != body.len() - 5 {
        return Ok((false, body));
    }
    if flags != 0 {
        return Err(Error::Protocol(format!(
            "cannot merge compressed or terminal model catalog frame: flags={flags}"
        )));
    }
    Ok((true, &body[5..]))
}

fn default_context_value(model: &ModelConfig, contexts: &[(String, String)]) -> String {
    if let Some(preset) = model.preset_context.as_deref() {
        if contexts.iter().any(|(value, _)| value == preset) {
            return preset.to_owned();
        }
        tracing::warn!(
            model_id = %model.id,
            preset_context = preset,
            "saved preset_context is not in available Cursor context options; falling back to default"
        );
    }
    if let Some(tokens) = model.context_window_tokens {
        if let Some((value, _)) = contexts
            .iter()
            .find(|(value, _)| parse_token_count(value) == Some(tokens))
        {
            return value.clone();
        }
    }
    DEFAULT_CONTEXT.to_owned()
}

fn default_effort_value(model: &ModelConfig, thinking: bool) -> Option<String> {
    if !thinking {
        return None;
    }
    if let Some(preset) = model.preset_effort.as_deref() {
        if EFFORTS.iter().any(|(value, _)| *value == preset) {
            return Some(preset.to_owned());
        }
        tracing::warn!(
            model_id = %model.id,
            preset_effort = preset,
            "saved preset_effort is not in supported Cursor efforts; falling back to default"
        );
    }
    Some(DEFAULT_EFFORT.to_owned())
}

fn duplicate_display_names(
    models: &[ModelConfig],
    plugin_models: &[PluginModelDescriptor],
) -> std::collections::HashSet<String> {
    let mut counts: std::collections::HashMap<String, usize> = std::collections::HashMap::new();
    for name in models
        .iter()
        .map(|m| m.display_name.as_str())
        .chain(plugin_models.iter().map(|m| m.display_name.as_str()))
    {
        let key = name.trim().to_ascii_lowercase();
        if !key.is_empty() {
            *counts.entry(key).or_insert(0) += 1;
        }
    }
    counts
        .into_iter()
        .filter_map(|(key, count)| (count > 1).then_some(key))
        .collect()
}

fn disambiguated_short_name(
    display_name: &str,
    provider_label: &str,
    duplicates: &std::collections::HashSet<String>,
) -> String {
    let key = display_name.trim().to_ascii_lowercase();
    let provider = provider_label.trim();
    if !duplicates.contains(&key)
        || provider.is_empty()
        || display_name
            .to_ascii_lowercase()
            .contains(&provider.to_ascii_lowercase())
    {
        return display_name.to_owned();
    }
    format!("{} · {}", display_name.trim(), provider)
}

#[cfg(test)]
fn available_model(model: &ModelConfig) -> AvailableModel {
    available_model_with_duplicates(model, &std::collections::HashSet::new(), None)
}

fn available_model_with_duplicates(
    model: &ModelConfig,
    duplicates: &std::collections::HashSet<String>,
    group_levels: Option<&[String]>,
) -> AvailableModel {
    let grouped = model.id.starts_with(crate::provider::routing::PREFIX);
    let mut contexts = context_options(model.context_window_tokens);
    if grouped {
        contexts.retain(|(v, _)| parse_token_count(v) <= model.context_window_tokens);
    }
    let default_context = default_context_value(model, &contexts);
    let choices: Vec<_>;
    let levels = if let Some(allowed) = group_levels {
        choices = [("none", "None"), ("minimal", "Minimal")]
            .into_iter()
            .chain(EFFORTS)
            .filter(|(name, _)| allowed.iter().any(|v| v == name))
            .collect();
        choices.as_slice()
    } else {
        &EFFORTS[..]
    };
    let default_effort = default_effort_value(model, !levels.is_empty())
        .filter(|v| levels.iter().any(|(n, _)| n == v))
        .or_else(|| levels.first().map(|(n, _)| n.to_string()));
    let default_fast = model.preset_fast.unwrap_or(false);
    let tooltip = model_tooltip(model);
    let provider_label = model_provider_label(model);
    let short_name = disambiguated_short_name(&model.display_name, &provider_label, duplicates);
    let variants = model_variants(
        &model.id,
        &model.display_name,
        &tooltip,
        &contexts,
        levels,
        &default_context,
        default_effort.as_deref(),
        default_fast,
    );
    let legacy_slugs = variants
        .iter()
        .filter_map(|variant| variant.legacy_slug.clone())
        .collect();
    AvailableModel {
        name: model.id.clone(),
        default_on: true,
        supports_agent: Some(true),
        degradation_status: Some(0),
        tooltip_data: Some(tooltip.clone()),
        supports_thinking: Some(levels.iter().any(|(v, _)| *v != "none")),
        supports_images: Some(!grouped),
        supports_max_mode: Some(true),
        client_display_name: Some(settings_display_name(&model.display_name, &provider_label)),
        server_model_name: Some(model.id.clone()),
        supports_non_max_mode: Some(true),
        tooltip_data_for_max_mode: Some(tooltip),
        is_recommended_for_background_composer: Some(false),
        supports_plan_mode: Some(true),
        inputbox_short_model_name: Some(short_name),
        supports_sandboxing: Some(true),
        supports_cmd_k: Some(false),
        parameter_definitions: model_parameters(&contexts, levels),
        variants,
        legacy_slugs,
        named_model_section_index: Some(1),
        vendor_name: Some("cursor".into()),
        vendor: Some(AvailableModelVendor {
            id: 6,
            display_name: "Cursor".into(),
        }),
        model_picker_badges: vec![ModelPickerBadge {
            label: provider_label,
            variant: 1,
            dismiss_on_selection: false,
        }],
    }
}

/// 设置 → 可用模型列表展示名：复用 `ModelPicker` 蓝色渠道徽章的视觉样式，
/// 在经典 IDE 与 Beta Agents Window（Molten）的 Markdown/HTML 名称渲染器中统一呈现渠道来源。
/// 模型选择器本身读取 `variants[].display_name` + `model_picker_badges`，输入框读取
/// `inputbox_short_model_name`，均不受此字段影响，不会重复显示徽章。
fn settings_display_name(display_name: &str, provider_label: &str) -> String {
    let badge = provider_label.trim();
    if badge.is_empty() {
        return display_name.to_owned();
    }
    let name = escape_html(display_name);
    let badge = escape_html(badge);
    format!(
        "{name} <span style=\"display: inline-flex; align-items: center; vertical-align: middle; margin-left: 6px; padding: 1px var(--cursor-spacing-0-75, 4px); border-radius: var(--cursor-radius-xs, 4px); font-size: 10px; line-height: 11px; font-weight: var(--cursor-font-weight-medium, 500); letter-spacing: 0.12px; text-transform: uppercase; background-color: var(--cursor-bg-accent-secondary, color-mix(in srgb, var(--cursor-accent, #3b82f6) 24%, transparent)); color: var(--cursor-text-accent-primary, var(--cursor-accent, #2563eb));\">{badge}</span>"
    )
}

fn escape_html(value: &str) -> String {
    let mut escaped = String::with_capacity(value.len());
    for ch in value.chars() {
        match ch {
            '&' => escaped.push_str("&amp;"),
            '<' => escaped.push_str("&lt;"),
            '>' => escaped.push_str("&gt;"),
            '"' => escaped.push_str("&quot;"),
            '\'' => escaped.push_str("&#39;"),
            other => escaped.push(other),
        }
    }
    escaped
}

/// 供应商 / 分组展示名：优先使用用户自定义的 `group_name`，留空时回退到 `base_url` 主机名。
fn model_provider_label(model: &ModelConfig) -> String {
    model
        .group_name
        .as_deref()
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .map(str::to_owned)
        .unwrap_or_else(|| provider_host(&model.base_url))
}

/// 徽章与备注回退标签：base_url 的主机名。入库时已校验为带主机的 HTTP(S) URL，
/// 解析失败仅是理论分支，此时原样返回 base_url。
fn provider_host(base_url: &str) -> String {
    reqwest::Url::parse(base_url.trim())
        .ok()
        .and_then(|url| url.host_str().map(str::to_lowercase))
        .unwrap_or_else(|| base_url.trim().into())
}

fn model_parameters(
    contexts: &[(String, String)],
    levels: &[(&str, &str)],
) -> Vec<ModelParameterDefinition> {
    let mut parameters = vec![ModelParameterDefinition {
        id: "context".into(),
        name: "Context".into(),
        markdown_tooltip: Some("Context size used to trigger conversation compaction.".into()),
        parameter_type: Some(ModelParameterType {
            boolean_parameter: None,
            enum_parameter: Some(EnumParameter {
                values: contexts
                    .iter()
                    .map(|(value, display_name)| EnumParameterValue {
                        value: value.clone(),
                        display_name: Some(display_name.clone()),
                    })
                    .collect(),
            }),
        }),
        is_cycleable_by_hotkey: Some(false),
    }];
    if !levels.is_empty() {
        parameters.push(effort_parameter(levels));
    }
    parameters.push(ModelParameterDefinition {
        id: "fast".into(),
        name: "Fast".into(),
        markdown_tooltip: Some("Significantly faster but consumes more usage".into()),
        parameter_type: Some(ModelParameterType {
            boolean_parameter: Some(BooleanParameter {
                values: vec![
                    BooleanParameterValue {
                        value: "false".into(),
                        display_name: None,
                        increases_model_cost: None,
                    },
                    BooleanParameterValue {
                        value: "true".into(),
                        display_name: Some("Fast".into()),
                        increases_model_cost: Some(true),
                    },
                ],
            }),
            enum_parameter: None,
        }),
        is_cycleable_by_hotkey: Some(false),
    });
    parameters
}

#[allow(clippy::too_many_arguments)]
fn model_variants(
    name: &str,
    display_name: &str,
    tooltip: &TooltipData,
    contexts: &[(String, String)],
    levels: &[(&str, &str)],
    default_context: &str,
    default_effort: Option<&str>,
    default_fast: bool,
) -> Vec<ModelVariant> {
    // 非思考模型没有 Effort 轴,变体网格只剩 Context × Fast。
    let efforts = if levels.is_empty() {
        vec![None]
    } else {
        levels.iter().copied().map(Some).collect()
    };
    let mut variants = Vec::with_capacity(contexts.len() * efforts.len() * 2);
    for (context, context_name) in contexts {
        for effort in &efforts {
            for fast in [false, true] {
                variants.push(model_variant(
                    name,
                    display_name,
                    tooltip,
                    context,
                    context_name,
                    *effort,
                    fast,
                    default_context,
                    default_effort,
                    default_fast,
                ));
            }
        }
    }
    variants
}

#[allow(clippy::too_many_arguments)]
fn model_variant(
    name: &str,
    display_name: &str,
    tooltip: &TooltipData,
    context: &str,
    context_name: &str,
    effort: Option<(&str, &str)>,
    fast: bool,
    default_context: &str,
    default_effort: Option<&str>,
    default_fast: bool,
) -> ModelVariant {
    let mut suffix = Vec::with_capacity(3);
    if context != default_context {
        suffix.push(context_name);
    }
    if let Some((_, effort_name)) = effort {
        suffix.push(effort_name);
    }
    if fast {
        suffix.push("Fast");
    }
    let suffix = suffix.join(" ");
    let display_name = if suffix.is_empty() {
        display_name.to_owned()
    } else {
        format!(
            "{display_name} <span style=\"color: var(--cursor-text-tertiary);\">{suffix}</span>"
        )
    };
    let is_default = context == default_context
        && fast == default_fast
        && effort.map(|(value, _)| value) == default_effort;
    let mut parameter_values = vec![ModelParameterValue {
        id: "context".into(),
        value: context.into(),
    }];
    if let Some((effort, _)) = effort {
        parameter_values.push(ModelParameterValue {
            id: "reasoning".into(),
            value: effort.into(),
        });
    }
    parameter_values.push(ModelParameterValue {
        id: "fast".into(),
        value: fast.to_string(),
    });
    ModelVariant {
        parameter_values,
        display_name: display_name.clone(),
        is_max_mode: false,
        is_default_max_config: is_default.then_some(true),
        is_default_non_max_config: is_default.then_some(true),
        tooltip_data: Some(tooltip.clone()),
        display_name_outside_picker: Some(display_name),
        variant_string_representation: Some(match effort {
            Some((effort, _)) => {
                format!("{name}[context={context},reasoning={effort},fast={fast}]")
            }
            None => format!("{name}[context={context},fast={fast}]"),
        }),
        legacy_slug: Some(format!(
            "{name}-{context}{}{}",
            effort
                .map(|(effort, _)| format!("-{effort}"))
                .unwrap_or_default(),
            if fast { "-fast" } else { "" }
        )),
    }
}

fn model_tooltip(model: &ModelConfig) -> TooltipData {
    let tooltip = model.tooltip_data.trim();
    let content = if tooltip.is_empty() {
        model_provider_label(model)
    } else {
        tooltip.to_owned()
    };
    TooltipData {
        markdown_content: Some(content),
    }
}

#[cfg(test)]
fn available_plugin_model(model: &PluginModelDescriptor) -> AvailableModel {
    available_plugin_model_with_duplicates(model, &std::collections::HashSet::new())
}

fn available_plugin_model_with_duplicates(
    model: &PluginModelDescriptor,
    duplicates: &std::collections::HashSet<String>,
) -> AvailableModel {
    let description = model
        .description
        .as_deref()
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .map(str::to_owned)
        .unwrap_or_else(|| model.plugin_name.clone());
    let tooltip = TooltipData {
        markdown_content: Some(description),
    };
    let short_name = disambiguated_short_name(&model.display_name, &model.plugin_name, duplicates);
    // Effort 与上下文档位由宿主统一提供,与内置模型一致;插件不再声明这两项。
    let contexts = context_options(None);
    let variants = model_variants(
        &model.id,
        &model.display_name,
        &tooltip,
        &contexts,
        &EFFORTS,
        DEFAULT_CONTEXT,
        Some(DEFAULT_EFFORT),
        false,
    );
    let legacy_slugs = variants
        .iter()
        .filter_map(|variant| variant.legacy_slug.clone())
        .collect();
    AvailableModel {
        name: model.id.clone(),
        default_on: true,
        supports_agent: Some(true),
        degradation_status: Some(0),
        tooltip_data: Some(tooltip.clone()),
        supports_thinking: Some(true),
        supports_images: Some(model.images),
        supports_max_mode: Some(false),
        client_display_name: Some(settings_display_name(
            &model.display_name,
            &model.plugin_name,
        )),
        server_model_name: Some(model.id.clone()),
        supports_non_max_mode: Some(true),
        tooltip_data_for_max_mode: Some(tooltip.clone()),
        is_recommended_for_background_composer: Some(false),
        supports_plan_mode: Some(true),
        inputbox_short_model_name: Some(short_name),
        supports_sandboxing: Some(true),
        supports_cmd_k: Some(false),
        parameter_definitions: model_parameters(&contexts, &EFFORTS),
        variants,
        legacy_slugs,
        named_model_section_index: Some(1),
        vendor_name: Some(model.provider_type.clone()),
        vendor: Some(AvailableModelVendor {
            id: 6,
            display_name: model.provider_type.clone(),
        }),
        model_picker_badges: vec![ModelPickerBadge {
            label: model.plugin_name.clone(),
            variant: 1,
            dismiss_on_selection: false,
        }],
    }
}

fn cli_local_model_credentials() -> agent::model_details::Credentials {
    agent::model_details::Credentials::ApiKeyCredentials(agent::ApiKeyCredentials {
        api_key: CLI_LOCAL_MODEL_API_KEY.into(),
        base_url: None,
    })
}

fn usable_plugin_model(model: &PluginModelDescriptor) -> agent::ModelDetails {
    usable_plugin_model_with_duplicates(model, &std::collections::HashSet::new())
}

fn usable_plugin_model_with_duplicates(
    model: &PluginModelDescriptor,
    duplicates: &std::collections::HashSet<String>,
) -> agent::ModelDetails {
    let label = disambiguated_short_name(&model.display_name, &model.plugin_name, duplicates);
    agent::ModelDetails {
        model_id: model.id.clone(),
        display_model_id: model.id.clone(),
        display_name: label.clone(),
        display_name_short: label,
        thinking_details: Some(agent::ThinkingDetails::default()),
        credentials: Some(cli_local_model_credentials()),
        ..Default::default()
    }
}

fn usable_model(model: &ModelConfig) -> agent::ModelDetails {
    usable_model_with_duplicates(model, &std::collections::HashSet::new())
}

fn usable_model_with_duplicates(
    model: &ModelConfig,
    duplicates: &std::collections::HashSet<String>,
) -> agent::ModelDetails {
    let provider_label = model_provider_label(model);
    let label = disambiguated_short_name(&model.display_name, &provider_label, duplicates);
    agent::ModelDetails {
        model_id: model.id.clone(),
        display_model_id: model.id.clone(),
        display_name: label.clone(),
        display_name_short: label,
        thinking_details: Some(agent::ThinkingDetails::default()),
        credentials: Some(cli_local_model_credentials()),
        ..Default::default()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{ModelType, OPENAI_CHAT_ENDPOINT};

    #[test]
    fn acp_picker_has_one_plain_variant_with_the_same_local_id_in_both_catalogs() {
        let choice = Choice {
            id: "acp:antigravity:beta".into(),
            name: "Antigravity · Test".into(),
            levels: vec![],
            effort: None,
        };
        let available = available_acp(&choice);
        let usable = usable_acp(&choice);
        assert_eq!(available.name, usable.model_id);
        assert_eq!(available.variants.len(), 1);
        assert_eq!(available.variants[0].display_name, usable.display_name);
        assert_eq!(
            available.variants[0]
                .variant_string_representation
                .as_deref(),
            Some(usable.model_id.as_str())
        );
        assert!(available.parameter_definitions.is_empty());
        assert_eq!(available.supports_images, Some(false));
        assert!(usable.thinking_details.is_none());
    }

    #[test]
    fn acp_picker_only_offers_the_levels_advertised_by_this_model() {
        let model = Choice {
            id: "acp:antigravity:beta".into(),
            name: "Antigravity · Beta".into(),
            levels: vec![
                ("low".into(), "Low".into()),
                ("xhigh".into(), "Extra".into()),
            ],
            effort: Some("xhigh".into()),
        };
        let item = available_acp(&model);
        assert_eq!(item.parameter_definitions.len(), 1);
        assert_eq!(item.parameter_definitions[0].id, "reasoning");
        assert_eq!(item.variants.len(), 2);
        assert_eq!(item.variants[0].parameter_values[0].value, "low");
        assert_eq!(item.variants[1].is_default_non_max_config, Some(true));
        assert_eq!(
            item.variants[1].variant_string_representation.as_deref(),
            Some("acp:antigravity:beta[reasoning=xhigh]")
        );
        assert!(usable_acp(&model).thinking_details.is_some());
    }

    fn model() -> ModelConfig {
        ModelConfig {
            id: "local-model-id".into(),
            provider_id: "local-provider-id".into(),
            sort_order: 0,
            display_name: "Local Model".into(),
            group_name: None,
            provider_icon: String::new(),
            visible_clients: control_api::HarnessClient::all(),
            model_type: ModelType::OpenAi,
            base_url: "https://provider.example/v1/chat/completions".into(),
            use_full_url: true,
            has_secret: true,
            tooltip_data: "Local Model".into(),
            model_id: "upstream-model".into(),
            reasoning_effort: None,
            openai_endpoint: OPENAI_CHAT_ENDPOINT.into(),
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
            created_at_ms: 0,
            updated_at_ms: 0,
        }
    }

    struct CatalogProvider;

    impl crate::provider::Provider for CatalogProvider {
        fn stream(
            &self,
            _invocation: crate::model::ModelInvocation,
            _cancellation: tokio_util::sync::CancellationToken,
        ) -> crate::provider::ProviderStream {
            Box::pin(futures_util::stream::empty())
        }
    }

    async fn catalog_request(router: axum::Router, path: &str) -> Bytes {
        use tower::ServiceExt;

        let response = router
            .oneshot(
                Request::post(path)
                    // Reject the upstream URL before any network request so
                    // catalog handlers exercise their local fallback.
                    .header(proxy::UPSTREAM_URL_HEADER, "http://invalid.example")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(response.status(), StatusCode::OK);
        axum::body::to_bytes(response.into_body(), 1024 * 1024)
            .await
            .unwrap()
    }

    #[tokio::test]
    async fn framed_catalog_filters_only_upstream_and_preserves_unknown_model_fields() {
        use CursorOfficialModels::*;
        // A named model with context_token_limit (field 15) not in our DTO.
        let named = b"\x12\x07\x0a\x03pro\x78\x2a";
        let auto = b"\x12\x06\x0a\x04auto";
        let toggle = b"\x7a\x04\x12\x02\x12\x00";
        let mut plugin = plugin_model();
        plugin.display_name = "Auto".into();
        let mut byok = model();
        byok.display_name = "Auto".into();
        let extra = AvailableModelsAddition {
            models: vec![available_model(&byok), available_plugin_model(&plugin)],
            ..Default::default()
        }
        .encode_to_vec();
        for (mode, keep_named, keep_auto) in [
            (ShowAll, true, true),
            (HideAuto, true, false),
            (AutoOnly, false, true),
            (HideAll, false, false),
        ] {
            let mut body = BytesMut::new();
            body.put_u8(0);
            body.put_u32((named.len() + auto.len() + toggle.len()) as u32);
            body.extend_from_slice(named);
            body.extend_from_slice(auto);
            body.extend_from_slice(toggle);
            let response = merge_response(
                proxy::BufferedResponse {
                    status: StatusCode::OK,
                    headers: Default::default(),
                    body: body.freeze(),
                },
                extra.clone(),
                Catalog::Available,
                mode,
            )
            .unwrap();
            let bytes = axum::body::to_bytes(response.into_body(), 1024 * 1024)
                .await
                .unwrap();
            let (framed, payload) = unary_payload(&bytes).unwrap();
            assert!(framed);
            let mut expected = Vec::new();
            if keep_named {
                expected.extend_from_slice(named);
            }
            if keep_auto {
                expected.extend_from_slice(auto);
                expected.extend_from_slice(toggle);
            }
            expected.extend_from_slice(&extra);
            assert_eq!(payload, expected);
        }
    }

    #[tokio::test]
    async fn real_account_can_hide_and_restore_official_models_without_restarting() {
        use crate::{
            cursor::{
                prompting::{PromptAssets, PromptCompiler},
                protocol::routes,
            },
            model::ModelConfigInput,
            storage::Store,
        };
        use axum::routing::post;
        use std::sync::{
            atomic::{AtomicUsize, Ordering},
            Arc,
        };
        use tower::ServiceExt;

        let store = Store::connect("sqlite::memory:").await.unwrap();
        let mut input: ModelConfigInput =
            serde_json::from_value(serde_json::to_value(model()).unwrap()).unwrap();
        input.api_key = Some("test-key".into());
        let local = store.create_model(&input).await.unwrap();
        let registry = TransportRegistry::new(
            store.clone(),
            Arc::new(CatalogProvider),
            PromptCompiler::new(PromptAssets::embedded().unwrap()),
        );
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let proxy = CursorProxy::for_test_upstream(
            crate::network::NetworkClients::new(store.clone()),
            format!("http://{}", listener.local_addr().unwrap()),
        );
        let hits = Arc::new(AtomicUsize::new(0));
        let count = hits.clone();
        let upstream = axum::Router::new().fallback(move |uri: axum::http::Uri| {
            count.fetch_add(1, Ordering::Relaxed);
            async move {
                let mut official = model();
                official.id = "official-only".into();
                let mut auto = model();
                auto.id = "default".into();
                let mut smart = model();
                smart.id = "auto-smart".into();
                let payload = if uri.path() == routes::AVAILABLE_MODELS.path {
                    AvailableModelsAddition {
                        model_names: vec![official.id.clone(), auto.id.clone(), smart.id.clone()],
                        models: vec![
                            available_model(&official),
                            available_model(&auto),
                            available_model(&smart),
                        ],
                        ..Default::default()
                    }
                    .encode_to_vec()
                } else {
                    UsableModelsAddition {
                        models: vec![
                            usable_model(&official),
                            usable_model(&auto),
                            usable_model(&smart),
                        ],
                    }
                    .encode_to_vec()
                };
                local_response(payload)
            }
        });
        let task = tokio::spawn(async move { axum::serve(listener, upstream).await.unwrap() });
        let app = axum::Router::new()
            .route(routes::AVAILABLE_MODELS.path, post(available_models))
            .route(routes::AI_GET_USABLE_MODELS.path, post(usable_models))
            .route(routes::AGENT_GET_USABLE_MODELS.path, post(usable_models))
            .layer(Extension(proxy))
            .with_state(registry.clone());
        let fetch = |path: &'static str| {
            let app = app.clone();
            async move {
                let response = app
                    .oneshot(
                        Request::post(path)
                            .header(header::AUTHORIZATION, "Bearer test-account")
                            .body(Body::empty())
                            .unwrap(),
                    )
                    .await
                    .unwrap();
                assert_eq!(response.status(), StatusCode::OK);
                axum::body::to_bytes(response.into_body(), 1024 * 1024)
                    .await
                    .unwrap()
            }
        };
        use CursorOfficialModels::*;
        assert_eq!(store.cursor_official_models().await.unwrap(), ShowAll);
        for (mode, official_ids, expected_hits) in [
            (ShowAll, vec!["official-only", "default", "auto-smart"], 3),
            (HideAuto, vec!["official-only"], 6),
            (AutoOnly, vec!["default", "auto-smart"], 9),
            (HideAll, vec![], 9),
            (ShowAll, vec!["official-only", "default", "auto-smart"], 12),
        ] {
            store.set_cursor_official_models(mode).await.unwrap();
            let mut expected = official_ids
                .into_iter()
                .map(str::to_owned)
                .collect::<Vec<_>>();
            expected.push(local.id.clone());
            let available =
                AvailableModelsAddition::decode(fetch(routes::AVAILABLE_MODELS.path).await)
                    .unwrap();
            assert_eq!(available.model_names, expected);
            assert_eq!(
                available.models.iter().map(|m| &m.name).collect::<Vec<_>>(),
                expected.iter().collect::<Vec<_>>()
            );
            assert_eq!(
                available.display_configuration,
                matches!(mode, HideAll | HideAuto).then(PickerDisplay::named_only)
            );
            assert_eq!(available.use_model_parameters, mode == HideAll);
            for endpoint in [
                routes::AI_GET_USABLE_MODELS,
                routes::AGENT_GET_USABLE_MODELS,
            ] {
                let usable = UsableModelsAddition::decode(fetch(endpoint.path).await).unwrap();
                assert_eq!(
                    usable
                        .models
                        .into_iter()
                        .map(|m| m.model_id)
                        .collect::<Vec<_>>(),
                    expected
                );
            }
            assert_eq!(hits.load(Ordering::Relaxed), expected_hits);
            assert!(registry.official_model("official-only"));
        }
        store.set_cursor_official_models(HideAll).await.unwrap();
        input.visible_clients = Some(vec![]);
        store.update_model(&local.id, &input).await.unwrap();
        let empty =
            AvailableModelsAddition::decode(fetch(routes::AVAILABLE_MODELS.path).await).unwrap();
        assert!(empty.models.is_empty() && empty.model_names.is_empty());
        assert_eq!(hits.load(Ordering::Relaxed), 12);
        task.abort();
        registry.shutdown().await;
    }

    #[tokio::test]
    async fn hidden_models_leave_every_cursor_catalog_and_default_route_but_stay_configured() {
        use crate::{
            cursor::prompting::{PromptAssets, PromptCompiler},
            model::ModelConfigInput,
            storage::Store,
        };
        use axum::routing::post;

        let store = Store::connect("sqlite::memory:").await.unwrap();
        let mut first: ModelConfigInput =
            serde_json::from_value(serde_json::to_value(model()).unwrap()).unwrap();
        first.sort_order = 0;
        first.api_key = Some("test-api-key".into());
        let first_model = store.create_model(&first).await.unwrap();
        let mut second = first.clone();
        second.sort_order = 1;
        second.display_name = "Second Model".into();
        let second_model = store.create_model(&second).await.unwrap();
        let clients = crate::network::NetworkClients::new(store.clone());
        let registry = TransportRegistry::new(
            store.clone(),
            std::sync::Arc::new(CatalogProvider),
            PromptCompiler::new(PromptAssets::embedded().unwrap()),
        );
        let router = axum::Router::new()
            .route("/available", post(available_models))
            .route("/usable", post(usable_models))
            .route("/cli-default", post(default_model_for_cli))
            .route("/default", post(default_model))
            .route("/nudge", post(default_model_nudge))
            .layer(Extension(CursorProxy::cursor(clients)))
            .with_state(registry);

        for (first_hidden, second_hidden) in
            [(false, false), (true, false), (true, true), (false, false)]
        {
            first.visible_clients = first_hidden.then(Vec::new);
            second.visible_clients = second_hidden.then(Vec::new);
            store.update_model(&first_model.id, &first).await.unwrap();
            store.update_model(&second_model.id, &second).await.unwrap();
            let expected = [
                (first_hidden, &first_model.id),
                (second_hidden, &second_model.id),
            ]
            .into_iter()
            .filter(|(hidden, _)| !hidden)
            .map(|(_, id)| id.clone())
            .collect::<Vec<_>>();
            let bytes = catalog_request(router.clone(), "/available").await;
            let available = AvailableModelsAddition::decode(bytes).unwrap();
            assert_eq!(available.model_names, expected);
            assert_eq!(
                available
                    .models
                    .iter()
                    .map(|model| model.name.clone())
                    .collect::<Vec<_>>(),
                expected
            );
            let bytes = catalog_request(router.clone(), "/usable").await;
            let usable = UsableModelsAddition::decode(bytes).unwrap();
            assert_eq!(
                usable
                    .models
                    .iter()
                    .map(|model| model.model_id.clone())
                    .collect::<Vec<_>>(),
                expected
            );
            let bytes = catalog_request(router.clone(), "/cli-default").await;
            let cli = agent::GetDefaultModelForCliResponse::decode(bytes).unwrap();
            assert_eq!(
                cli.model.map(|model| model.model_id),
                expected.first().cloned()
            );
            let bytes = catalog_request(router.clone(), "/default").await;
            let default = DefaultModelResponse::decode(bytes).unwrap();
            assert_eq!(default.model, expected.first().cloned().unwrap_or_default());
            assert_eq!(default.thinking_model, default.model);
            let bytes = catalog_request(router.clone(), "/nudge").await;
            let nudge = DefaultModelNudgeDataResponse::decode(bytes).unwrap();
            assert_eq!(nudge.models_with_no_default_switch, expected);
            let configured = store.models().await.unwrap();
            assert_eq!(configured.len(), 2);
            assert_eq!(configured[0].visible_clients.is_empty(), first_hidden);
            assert_eq!(configured[1].visible_clients.is_empty(), second_hidden);
            assert!(store.model(&first_model.id).await.unwrap().is_some());
        }
    }

    #[test]
    fn cli_model_details_use_local_routing_credentials() {
        let details = usable_model(&model());
        assert_eq!(details.model_id, "local-model-id");
        assert_eq!(details.display_name, "Local Model");
        let agent::model_details::Credentials::ApiKeyCredentials(credentials) =
            details.credentials.expect("API credentials")
        else {
            panic!("expected API key credentials");
        };
        assert_eq!(credentials.api_key, CLI_LOCAL_MODEL_API_KEY);
        assert_eq!(credentials.base_url, None);
        assert_ne!(credentials.api_key, "provider-secret");
    }

    fn plugin_model() -> PluginModelDescriptor {
        PluginModelDescriptor {
            pending: false,
            configured_clients: control_api::HarnessClient::all(),
            id: "plugin:test/provider/model".into(),
            plugin_id: "plugin:test".into(),
            plugin_name: "Test Plugin".into(),
            provider_id: "provider".into(),
            model_id: "model".into(),
            display_name: "Plugin Model".into(),
            description: None,
            icon: String::new(),
            provider_type: "test".into(),
            max_output_tokens: None,
            images: false,
            image_generation: false,
            supports_image_generation: false,
            enabled: true,
            visible_clients: control_api::HarnessClient::all(),
        }
    }

    #[test]
    fn cli_plugin_model_details_use_local_routing_credentials() {
        let details = usable_plugin_model(&plugin_model());
        assert_eq!(details.model_id, "plugin:test/provider/model");
        let agent::model_details::Credentials::ApiKeyCredentials(credentials) =
            details.credentials.expect("API credentials")
        else {
            panic!("expected API key credentials");
        };
        assert_eq!(credentials.api_key, CLI_LOCAL_MODEL_API_KEY);
        assert_eq!(credentials.base_url, None);
    }

    #[test]
    fn cli_default_responses_use_the_local_model_id() {
        let models = vec![model()];
        let details = default_model_details(&models, &[]).expect("default model");
        assert_eq!(details.model_id, "local-model-id");

        let response = default_model_response(&models, &[]);
        assert_eq!(response.model, "local-model-id");
        assert_eq!(response.thinking_model, "local-model-id");

        let nudge = default_model_nudge_response(&models, &[]);
        assert_eq!(nudge.models_with_no_default_switch, vec!["local-model-id"]);
    }

    #[test]
    fn available_model_tooltip_falls_back_to_group_name_then_host() {
        let mut with_tooltip = model();
        with_tooltip.group_name = Some("DeepSeek".into());
        with_tooltip.tooltip_data = "Custom note".into();
        let available = available_model(&with_tooltip);
        assert_eq!(
            available
                .tooltip_data
                .as_ref()
                .and_then(|t| t.markdown_content.as_deref()),
            Some("Custom note")
        );
        assert_eq!(available.model_picker_badges[0].label, "DeepSeek");
        assert!(available
            .client_display_name
            .as_deref()
            .is_some_and(
                |name| name.starts_with("Local Model <span ") && name.contains(">DeepSeek</span>")
            ));
        assert_eq!(
            available.inputbox_short_model_name.as_deref(),
            Some("Local Model")
        );

        let mut group_fallback = model();
        group_fallback.group_name = Some("DeepSeek".into());
        group_fallback.tooltip_data = "   ".into();
        let available = available_model(&group_fallback);
        assert_eq!(
            available
                .tooltip_data
                .as_ref()
                .and_then(|t| t.markdown_content.as_deref()),
            Some("DeepSeek")
        );
        assert_eq!(
            available
                .tooltip_data_for_max_mode
                .as_ref()
                .and_then(|t| t.markdown_content.as_deref()),
            Some("DeepSeek")
        );
        assert_eq!(
            available.variants[0]
                .tooltip_data
                .as_ref()
                .and_then(|t| t.markdown_content.as_deref()),
            Some("DeepSeek")
        );

        let mut host_fallback = model();
        host_fallback.group_name = None;
        host_fallback.tooltip_data = String::new();
        let available = available_model(&host_fallback);
        assert_eq!(
            available
                .tooltip_data
                .as_ref()
                .and_then(|t| t.markdown_content.as_deref()),
            Some("provider.example")
        );
        assert_eq!(available.model_picker_badges[0].label, "provider.example");
    }

    #[test]
    fn available_plugin_model_uses_plugin_name_for_badge_and_tooltip_fallback() {
        let mut descriptor = PluginModelDescriptor {
            pending: false,
            configured_clients: control_api::HarnessClient::all(),
            id: "plugin:community.demo/provider/model".into(),
            plugin_id: "community.demo".into(),
            plugin_name: "百度搭子".into(),
            provider_id: "provider".into(),
            model_id: "model".into(),
            display_name: "Demo Model".into(),
            description: None,
            icon: String::new(),
            provider_type: "openai".into(),
            max_output_tokens: None,
            images: false,
            image_generation: false,
            supports_image_generation: false,
            enabled: true,
            visible_clients: control_api::HarnessClient::all(),
        };
        let available = available_plugin_model(&descriptor);
        assert_eq!(available.model_picker_badges[0].label, "百度搭子");
        assert!(available
            .client_display_name
            .as_deref()
            .is_some_and(
                |name| name.starts_with("Demo Model <span ") && name.contains(">百度搭子</span>")
            ));
        assert_eq!(
            available.inputbox_short_model_name.as_deref(),
            Some("Demo Model")
        );
        assert_eq!(
            available
                .tooltip_data
                .as_ref()
                .and_then(|tooltip| tooltip.markdown_content.as_deref()),
            Some("百度搭子")
        );

        descriptor.description = Some("Custom plugin description".into());
        let with_description = available_plugin_model(&descriptor);
        assert_eq!(with_description.model_picker_badges[0].label, "百度搭子");
        assert_eq!(
            with_description
                .tooltip_data
                .as_ref()
                .and_then(|tooltip| tooltip.markdown_content.as_deref()),
            Some("Custom plugin description")
        );
    }

    #[test]
    fn settings_display_name_escapes_html_and_omits_empty_badge() {
        assert_eq!(settings_display_name("Plain Model", "   "), "Plain Model");
        let rendered = settings_display_name("A < B", "X & \"Y\"");
        assert!(rendered.starts_with("A &lt; B <span "));
        assert!(rendered.contains(">X &amp; &quot;Y&quot;</span>"));
    }

    #[test]
    fn declared_one_million_window_defaults_cursor_variant_to_1m() {
        let mut config = model();
        config.context_window_tokens = Some(1_000_000);
        let available = available_model(&config);
        let defaults: Vec<_> = available
            .variants
            .iter()
            .filter(|v| v.is_default_non_max_config == Some(true))
            .collect();
        assert_eq!(defaults.len(), 1);
        assert_eq!(
            defaults[0].variant_string_representation.as_deref(),
            Some("local-model-id[context=1m,reasoning=high,fast=false]")
        );
        assert!(
            !defaults[0].display_name.contains("1M"),
            "default 1M variant should not redundantly repeat 1M in suffix: {}",
            defaults[0].display_name
        );
    }

    #[test]
    fn saved_cursor_presets_select_default_variant_and_invalid_presets_fallback() {
        let mut config = model();
        config.context_window_tokens = Some(1_000_000);
        config.preset_context = Some("500k".into());
        config.preset_effort = Some("medium".into());
        config.preset_fast = Some(true);
        let available = available_model(&config);
        let defaults: Vec<_> = available
            .variants
            .iter()
            .filter(|v| v.is_default_non_max_config == Some(true))
            .collect();
        assert_eq!(defaults.len(), 1);
        assert_eq!(
            defaults[0].variant_string_representation.as_deref(),
            Some("local-model-id[context=500k,reasoning=medium,fast=true]")
        );

        let mut invalid = model();
        invalid.context_window_tokens = Some(1_000_000);
        invalid.preset_context = Some("128000".into()); // not in context_options(Some(1_000_000))
        invalid.preset_effort = Some("bogus".into());
        let fallback = available_model(&invalid);
        let fallback_defaults: Vec<_> = fallback
            .variants
            .iter()
            .filter(|v| v.is_default_non_max_config == Some(true))
            .collect();
        assert_eq!(fallback_defaults.len(), 1);
        assert_eq!(
            fallback_defaults[0]
                .variant_string_representation
                .as_deref(),
            Some("local-model-id[context=1m,reasoning=high,fast=false]")
        );
    }

    #[test]
    fn duplicate_display_names_disambiguate_with_provider_label_only_when_colliding() {
        let mut first = model();
        first.id = "m-a".into();
        first.display_name = "Claude Sonnet".into();
        first.group_name = Some("RelayA".into());

        let mut second = model();
        second.id = "m-b".into();
        second.display_name = "Claude Sonnet".into();
        second.group_name = Some("RelayB".into());

        let mut unique = model();
        unique.id = "m-c".into();
        unique.display_name = "Unique Model".into();
        unique.group_name = Some("RelayA".into());

        let all = [first.clone(), second.clone(), unique.clone()];
        let duplicates = duplicate_display_names(&all, &[]);

        let avail_a = available_model_with_duplicates(&first, &duplicates, None);
        let avail_b = available_model_with_duplicates(&second, &duplicates, None);
        let avail_u = available_model_with_duplicates(&unique, &duplicates, None);

        assert_eq!(
            avail_a.inputbox_short_model_name.as_deref(),
            Some("Claude Sonnet · RelayA")
        );
        assert_eq!(
            avail_b.inputbox_short_model_name.as_deref(),
            Some("Claude Sonnet · RelayB")
        );
        assert_eq!(
            avail_u.inputbox_short_model_name.as_deref(),
            Some("Unique Model")
        );

        let usable_a = usable_model_with_duplicates(&first, &duplicates);
        let usable_u = usable_model_with_duplicates(&unique, &duplicates);
        assert_eq!(usable_a.display_name, "Claude Sonnet · RelayA");
        assert_eq!(usable_u.display_name, "Unique Model");
    }
}
