//! OpenAI Codex App Server v2 over private stdio. The host never runs model tools.
use super::{record, Action, Conversation, Kind, Trace};
use crate::provider::CallRecorder;
use serde_json::{json, Value};
use std::{path::Path, time::Duration};
use tokio::{
    io::{AsyncBufRead, AsyncBufReadExt, AsyncReadExt, AsyncWrite, AsyncWriteExt},
    process::Command,
    time::timeout,
};

type Result<T> = std::result::Result<T, &'static str>;

pub(super) fn configure(command: &mut Command, cwd: &Path, token: &str) {
    // https://developers.openai.com/siwc/token-sharing-open-source/codex-app-server
    command
        .env("CODEX_HOME", cwd)
        .env("ACCESS_TOKEN", token)
        .args(["app-server", "--listen", "stdio://"]);
    for option in [
        r#"model_provider="openai_chatgpt_plan""#,
        r#"model_providers.openai_chatgpt_plan.name="ChatGPT plan""#,
        r#"model_providers.openai_chatgpt_plan.base_url="https://api.openai.com/v1""#,
        r#"model_providers.openai_chatgpt_plan.env_key="ACCESS_TOKEN""#,
        r#"model_providers.openai_chatgpt_plan.wire_api="responses""#,
        "model_providers.openai_chatgpt_plan.requires_openai_auth=false",
        "model_providers.openai_chatgpt_plan.supports_websockets=false",
        r#"shell_environment_policy.inherit="none""#,
        r#"web_search="disabled""#,
        "analytics.enabled=false",
        "features.shell_tool=false",
        "features.apps=false",
        "features.plugins=false",
        "features.multi_agent=false",
    ] {
        command.args(["-c", option]);
    }
}

struct Client<W, R> {
    input: W,
    output: R,
    next: u64,
}
impl<W: AsyncWrite + Unpin, R: AsyncBufRead + Unpin> Client<W, R> {
    async fn send(&mut self, msg: Value) -> Result<()> {
        let mut line = serde_json::to_vec(&msg).map_err(|_| "protocol")?;
        line.push(b'\n');
        self.input.write_all(&line).await.map_err(|_| "closed")
    }

    async fn read(&mut self) -> Result<Value> {
        loop {
            let mut line = Vec::new();
            timeout(
                Duration::from_secs(600),
                (&mut self.output)
                    .take(8 * 1024 * 1024)
                    .read_until(b'\n', &mut line),
            )
            .await
            .map_err(|_| "timeout")?
            .map_err(|_| "closed")?;
            if line.last() != Some(&b'\n') {
                return Err("closed");
            }
            let msg: Value = serde_json::from_slice(&line).map_err(|_| "protocol")?;
            if msg.get("id").is_some() && msg.get("method").is_some() {
                self.send(json!({"id":msg["id"],"error":{"code":-32601,"message":"Host interaction disabled"}})).await?;
                continue;
            }
            return Ok(msg);
        }
    }

    async fn call(&mut self, method: &str, params: Value) -> Result<Value> {
        self.next += 1;
        self.send(json!({"id":self.next,"method":method,"params":params}))
            .await?;
        loop {
            let mut msg = self.read().await?;
            if msg["id"] == self.next {
                if msg["result"].is_null() {
                    return Err(match method {
                        "model/list" => "model",
                        "thread/start" => "session",
                        "turn/start" => "prompt",
                        _ => "protocol",
                    });
                }
                return Ok(msg["result"].take());
            }
        }
    }

    async fn catalog(&mut self) -> Result<Vec<Value>> {
        self.call("initialize",json!({"clientInfo":{"name":"CR BYOK","title":"CR BYOK","version":env!("CARGO_PKG_VERSION")}})).await?;
        self.send(json!({"method":"initialized","params":{}}))
            .await?;
        let mut models = Vec::new();
        let mut cursor = Value::Null;
        for _ in 0..32 {
            let result = self
                .call("model/list", json!({"cursor":cursor,"limit":100}))
                .await?;
            for m in result["data"].as_array().ok_or("protocol")? {
                let Some(id) = m["model"].as_str().filter(|s| !s.is_empty()) else {
                    continue;
                };
                if m["hidden"] == true || models.iter().any(|v: &Value| v["value"] == id) {
                    continue;
                }
                let levels: Vec<_> = m["supportedReasoningEfforts"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .filter_map(|l| l["reasoningEffort"].as_str())
                    .map(|v| json!({"label":v,"value":v}))
                    .collect();
                models.push(json!({"value":id,"label":m["displayName"].as_str().unwrap_or(id),"levels":levels,"effort":m["defaultReasoningEffort"],"default":m["isDefault"]}));
            }
            cursor = result["nextCursor"].clone();
            if cursor.as_str().is_none_or(str::is_empty) {
                return if models.is_empty() {
                    Err("model")
                } else {
                    Ok(models)
                };
            }
        }
        Err("protocol")
    }

    async fn turn(
        &mut self,
        params: Value,
        emit: &(impl Fn(Value) -> bool + Sync),
        recorder: Option<&CallRecorder>,
    ) -> Result<Value> {
        let thread = params["threadId"].clone();
        let started = self.call("turn/start", params).await?;
        let turn = started["turn"]["id"].as_str().ok_or("protocol")?;
        let mut usage = Value::Null;
        let mut text = false;
        loop {
            let msg = self.read().await?;
            let p = &msg["params"];
            if p["threadId"] != thread {
                continue;
            }
            match msg["method"].as_str() {
                Some("item/agentMessage/delta") if p["turnId"] == turn => {
                    let chunk = p["delta"].as_str().ok_or("protocol")?;
                    if !emit(json!({"type":"chunk","text":chunk})) {
                        return Err("closed");
                    }
                    text |= !chunk.is_empty();
                    if let Some(r) = recorder {
                        let _ = r
                            .event(&crate::provider::ModelEvent::TextDelta(chunk.to_owned()))
                            .await;
                        let _ = r.response_chunk(chunk.as_bytes()).await;
                    }
                }
                Some("thread/tokenUsage/updated") if p["turnId"] == turn => {
                    let u = &p["tokenUsage"]["last"];
                    usage = json!({"inputTokens":u["inputTokens"],"outputTokens":u["outputTokens"],"totalTokens":u["totalTokens"],"cachedReadTokens":u["cachedInputTokens"],"cachedWriteTokens":u["cacheWriteInputTokens"],"thoughtTokens":u["reasoningOutputTokens"]});
                }
                Some("turn/completed") if p["turn"]["id"] == turn => {
                    return match p["turn"]["status"].as_str() {
                        Some("completed") if text => {
                            Ok(json!({"stopReason":"end_turn","usage":usage}))
                        }
                        Some("interrupted") => Err("interrupted"),
                        _ => Err("prompt"),
                    }
                }
                _ => {}
            }
        }
    }
}

pub(super) async fn serve(
    input: impl AsyncWrite + Unpin,
    output: impl AsyncBufRead + Unpin,
    cwd: &Path,
    conversation: Conversation<'_>,
    emit: &(impl Fn(Value) -> bool + Sync),
    expires: i64,
) -> Result<()> {
    let mut client = Client {
        input,
        output,
        next: 0,
    };
    let models = client.catalog().await?;
    let mut selected = models
        .iter()
        .find(|v| v["default"] == true)
        .unwrap_or(&models[0]);
    let mut selected_effort = selected["effort"].clone();
    let mut thread = None;
    let mut task: Option<(String, Option<Trace>)> = None;
    let mut commands = match conversation {
        Conversation::Catalog => {
            emit(json!({"type":"catalog","models":models}));
            return Ok(());
        }
        Conversation::Task(prompt, trace) => {
            task = Some((prompt.to_owned(), trace.map(|t| *t)));
            None
        }
        Conversation::Cursor(rx) | Conversation::Panel(rx) => Some(rx),
        Conversation::Login => return Err("protocol"),
        Conversation::Status => return Ok(()),
    };
    loop {
        let (text, effort, trace) = if let Some((text, trace)) = task.take() {
            (text, None, trace)
        } else {
            let remaining = expires - super::super::state::now_ms() - 30_000;
            if !emit(
                json!({"type":"ready","models":models,"model":selected["value"],"levels":selected["levels"],"effort":selected_effort}),
            ) {
                return Ok(());
            }
            if remaining <= 0 {
                return Err("auth");
            }
            let (action, trace) = timeout(
                Duration::from_millis(remaining.min(1_800_000) as u64),
                commands.as_mut().ok_or("closed")?.recv(),
            )
            .await
            .map_err(|_| "timeout")?
            .ok_or("closed")?;
            let choose = |id: &str| models.iter().find(|v| v["value"] == id).ok_or("model");
            match action {
                Action::Model { model } => {
                    selected = choose(&model)?;
                    selected_effort = selected["effort"].clone();
                    continue;
                }
                Action::Prompt {
                    text,
                    model,
                    effort,
                } => {
                    if let Some(id) = model {
                        selected = choose(&id)?;
                    }
                    (text, effort, trace)
                }
                Action::Disconnect => return Ok(()),
                _ => return Err("protocol"),
            }
        };
        if text.trim().is_empty() || text.len() > 256 * 1024 {
            return Err("prompt");
        }
        let model = selected["value"].as_str().ok_or("model")?;
        let levels = selected["levels"].as_array().ok_or("protocol")?;
        if effort
            .as_ref()
            .is_some_and(|e| !levels.iter().any(|v| v["value"] == e.as_str()))
        {
            return Err("effort");
        }
        let effort = effort.as_deref().or_else(|| {
            selected["effort"]
                .as_str()
                .filter(|e| levels.iter().any(|v| v["value"] == *e))
        });
        selected_effort = json!(effort);
        if thread.is_none() {
            let opened=client.call("thread/start",json!({"model":model,"cwd":cwd,"sandbox":"read-only","approvalPolicy":"never","ephemeral":true})).await?;
            thread = Some(opened["thread"]["id"].as_str().ok_or("session")?.to_owned());
        }
        let recorder = if let Some(t) = trace {
            t.start(
                Kind::Codex,
                model,
                selected["label"].as_str().unwrap_or(model),
                effort,
            )
            .await
        } else {
            None
        };
        let _guard = recorder.as_ref().map(CallRecorder::cancel_on_drop);
        let args = json!({"threadId":thread,"model":model,"effort":effort,"input":[{"type":"text","text":text}]});
        if let Some(r) = &recorder {
            // Respect the existing local detail setting. Never store thread IDs or credentials.
            let body =
                json!({"method":"turn/start","model":model,"effort":effort,"input":args["input"]});
            let _ = r.request(json!({}), body.to_string().into()).await;
        }
        let result = client.turn(args, emit, recorder.as_ref()).await;
        if let Some(r) = &recorder {
            record::finish(r, &result, result.is_ok()).await;
        }
        result?;
        if commands.is_none() || !emit(json!({"type":"done","reason":"end_turn"})) {
            return Ok(());
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn accepts_only_own_completed_turn_and_denies_host_requests() {
        for status in ["completed", "interrupted", "failed"] {
            let input = [
                json!({"id":1,"result":{"turn":{"id":"one"}}}),
                json!({"id":33,"method":"item/commandExecution/requestApproval","params":{}}),
                json!({"method":"item/agentMessage/delta","params":{"threadId":"other","turnId":"one","delta":"private"}}),
                json!({"method":"item/agentMessage/delta","params":{"threadId":"first","turnId":"stale","delta":"stale"}}),
                json!({"method":"item/agentMessage/delta","params":{"threadId":"first","turnId":"one","delta":"ok"}}),
                json!({"method":"thread/tokenUsage/updated","params":{"threadId":"first","turnId":"one","tokenUsage":{"last":{"inputTokens":12,"cachedInputTokens":3}}}}),
                json!({"method":"turn/completed","params":{"threadId":"first","turn":{"id":"one","status":status}}}),
            ].into_iter().map(|v|format!("{v}\n")).collect::<String>();
            let mut sent = Vec::new();
            let mut client = Client {
                input: &mut sent,
                output: input.as_bytes(),
                next: 0,
            };
            let answer = parking_lot::Mutex::new(String::new());
            let result = client
                .turn(
                    json!({"threadId":"first"}),
                    &|event| {
                        answer.lock().push_str(event["text"].as_str().unwrap());
                        true
                    },
                    None,
                )
                .await;
            assert_eq!(answer.into_inner(), "ok");
            assert!(String::from_utf8(sent)
                .unwrap()
                .contains("Host interaction disabled"));
            assert_eq!(result.is_ok(), status == "completed");
            if let Ok(r) = result {
                assert_eq!(r["usage"]["cachedReadTokens"], 3);
            }
        }
    }

    #[tokio::test]
    async fn catalog_skips_hidden_models_and_follows_pagination_without_starting_a_thread() {
        let responses = concat!(
            r#"{"id":1,"result":{}}"#,
            "\n",
            r#"{"id":2,"result":{"data":[{"model":"hidden","hidden":true}],"nextCursor":"next"}}"#,
            "\n",
            r#"{"id":3,"result":{"data":[{"model":"m","displayName":"Visible","supportedReasoningEfforts":[{"reasoningEffort":"high"}],"defaultReasoningEffort":"high"}]}}"#,
            "\n",
        );
        let mut sent = Vec::new();
        let mut client = Client {
            input: &mut sent,
            output: responses.as_bytes(),
            next: 0,
        };
        let models = client.catalog().await.unwrap();
        assert_eq!(models.len(), 1);
        assert_eq!(models[0]["levels"][0]["value"], "high");
        let sent = String::from_utf8(sent).unwrap();
        assert!(sent.contains("next") && !sent.contains("thread/start"));
    }
}
