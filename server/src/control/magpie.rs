use std::{env, fs, path::PathBuf, time::Duration};

use serde_json::Value;

use crate::{model::ProviderModelInput, Error, Result};

const DEFAULT_PORT: u16 = 3425;
const APP_API_KEY: &str = "magpie-crbyok";

pub(super) struct LocalMagpie {
    pub port: u16,
    pub models: Vec<ProviderModelInput>,
}

pub(super) async fn discover() -> Result<LocalMagpie> {
    let client = reqwest::Client::builder()
        .no_proxy()
        .redirect(reqwest::redirect::Policy::none())
        .connect_timeout(Duration::from_secs(2))
        .timeout(Duration::from_secs(5))
        .build()?;

    for port in candidate_ports() {
        let hello_url = format!("http://127.0.0.1:{port}/api/hello");
        let Ok(response) = client.get(&hello_url).send().await else {
            continue;
        };
        let Ok(response) = response.error_for_status() else {
            continue;
        };
        let Ok(hello) = response.json::<Value>().await else {
            continue;
        };
        if hello.get("name").and_then(Value::as_str) != Some("magpie") {
            continue;
        }

        let catalog_url = format!("http://127.0.0.1:{port}/v1/models?kind=chat");
        let response = client
            .get(catalog_url)
            .bearer_auth(APP_API_KEY)
            .send()
            .await
            .map_err(|error| Error::Provider(format!("无法读取本机 Magpie 模型目录：{error}")))?
            .error_for_status()
            .map_err(|error| Error::Provider(format!("读取本机 Magpie 模型目录失败：{error}")))?;
        let body = response
            .json::<Value>()
            .await
            .map_err(|error| Error::Provider(format!("本机 Magpie 返回了无效模型目录：{error}")))?;
        let items = body
            .get("data")
            .or_else(|| body.get("models"))
            .and_then(Value::as_array)
            .ok_or_else(|| Error::Provider("本机 Magpie 模型目录缺少模型列表".into()))?;
        let models = items.iter().filter_map(provider_model).collect::<Vec<_>>();
        if models.is_empty() {
            return Err(Error::Provider(
                "本机 Magpie 当前没有可导入的聊天模型".into(),
            ));
        }
        return Ok(LocalMagpie { port, models });
    }

    Err(Error::RunNotFound(
        "未在本机 127.0.0.1 发现正在运行的 Magpie".into(),
    ))
}

fn candidate_ports() -> Vec<u16> {
    let mut ports = Vec::new();
    if let Some(port) = configured_port() {
        ports.push(port);
    }
    if !ports.contains(&DEFAULT_PORT) {
        ports.push(DEFAULT_PORT);
    }
    ports
}

fn configured_port() -> Option<u16> {
    let config_dir = env::var_os("XDG_CONFIG_HOME")
        .map(PathBuf::from)
        .or_else(|| dirs::home_dir().map(|home| home.join(".config")))?;
    let settings = fs::read(config_dir.join("magpie").join("settings.json")).ok()?;
    let settings: Value = serde_json::from_slice(&settings).ok()?;
    let port = settings.get("port")?.as_u64()?;
    u16::try_from(port).ok().filter(|port| *port != 0)
}

fn provider_model(value: &Value) -> Option<ProviderModelInput> {
    if value
        .get("kind")
        .and_then(Value::as_str)
        .is_some_and(|kind| kind != "chat")
    {
        return None;
    }
    let model_id = value.get("id")?.as_str()?.trim();
    if model_id.is_empty() {
        return None;
    }
    let display_name = value
        .get("display_name")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|name| !name.is_empty())
        .unwrap_or(model_id);
    let context_window_tokens = value
        .get("context_window")
        .and_then(Value::as_u64)
        .filter(|tokens| *tokens > 0);
    let max_completion_tokens = value
        .get("max_output_tokens")
        .and_then(Value::as_u64)
        .filter(|tokens| *tokens > 0);

    Some(ProviderModelInput {
        image_generation: false,
        model_id: model_id.to_owned(),
        display_name: Some(display_name.to_owned()),
        tooltip_data: String::new(),
        visible_clients: None,
        reasoning_effort: None,
        supported_reasoning_levels: reasoning_levels(value),
        context_window_tokens,
        max_completion_tokens,
        anthropic_max_tokens: None,
        anthropic_thinking_effort: None,
        thinking_budget_tokens: None,
        preset_context: None,
        preset_effort: None,
        preset_fast: None,
    })
}

fn reasoning_levels(value: &Value) -> Vec<String> {
    if let Some(levels) = value.get("reasoning_levels").and_then(Value::as_array) {
        return levels
            .iter()
            .filter_map(Value::as_str)
            .map(str::to_owned)
            .collect();
    }

    value
        .get("supported_reasoning_levels")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(|level| level.get("effort").and_then(Value::as_str))
        .map(str::to_owned)
        .collect()
}
