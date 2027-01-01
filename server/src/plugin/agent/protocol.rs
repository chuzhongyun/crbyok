use super::{record, Action, Conversation, Input, Trace};
use crate::provider::{CallRecorder, ModelEvent};
use serde_json::{json, Value};
use std::{path::Path, time::Duration};
use tokio::{
    io::{AsyncBufRead, AsyncBufReadExt, AsyncReadExt, AsyncWrite, AsyncWriteExt},
    sync::mpsc,
    time::timeout,
};

type Result<T> = std::result::Result<T, &'static str>;

struct Client<W, R, F> {
    input: W,
    output: R,
    emit: F,
    next: u64,
    session: Option<String>,
    recorder: Option<CallRecorder>,
    has_text: bool,
}

impl<W: AsyncWrite + Unpin, R: AsyncBufRead + Unpin, F: Fn(Value) -> bool> Client<W, R, F> {
    async fn write(&mut self, msg: Value) -> Result<()> {
        let mut bytes = serde_json::to_vec(&msg).map_err(|_| "protocol")?;
        bytes.push(b'\n');
        self.input.write_all(&bytes).await.map_err(|_| "closed")
    }

    async fn prompt(&mut self, text: &str, config: &Config, trace: Option<Trace>) -> Result<Value> {
        if text.trim().is_empty() || text.len() > 256 * 1024 {
            return Err("prompt");
        }
        self.has_text = false;
        if let Some(trace) = trace {
            let label = config
                .models
                .iter()
                .find(|v| v["value"] == config.model)
                .and_then(|v| v["label"].as_str())
                .unwrap_or(&config.model);
            self.recorder = trace
                .start(
                    super::Kind::Antigravity,
                    &config.model,
                    label,
                    config.effort.as_deref(),
                )
                .await;
        }
        let _guard = self.recorder.as_ref().map(CallRecorder::cancel_on_drop);
        if let Some(recorder) = &self.recorder {
            record::request(recorder, text).await;
        }
        let result = self
            .call(
                "session/prompt",
                json!({"sessionId":self.session,"prompt":[{"type":"text","text":text}]}),
            )
            .await;
        if let Some(recorder) = self.recorder.take() {
            record::finish(&recorder, &result, self.has_text).await;
        }
        result
    }

    async fn set(&mut self, key: &str, value: &str) -> Result<Config> {
        let info = self
            .call(
                "session/set_config_option",
                json!({"sessionId":self.session,"configId":key,"value":value}),
            )
            .await
            .map_err(|e| {
                if key == "thought_level" && e == "model" {
                    "effort"
                } else {
                    e
                }
            })?;
        let config = Config::read(&info);
        match key {
            "model" if config.model != value => Err("model"),
            "thought_level" if config.effort.as_deref() != Some(value) => Err("effort"),
            _ => Ok(config),
        }
    }

    async fn configure(
        &mut self,
        config: &mut Config,
        model: Option<&str>,
        effort: Option<&str>,
    ) -> Result<()> {
        if let Some(model) = model.filter(|m| !m.is_empty() && *m != config.model) {
            if !config.models.iter().any(|v| v["value"] == model) {
                return Err("model");
            }
            *config = self.set("model", model).await?;
        }
        if let Some(effort) = effort {
            if !config.levels.iter().any(|v| v["value"] == effort) {
                return Err("effort");
            }
            if config.effort.as_deref() != Some(effort) {
                let next = self.set("thought_level", effort).await?;
                if next.model != config.model {
                    return Err("model");
                }
                *config = next;
            }
        }
        Ok(())
    }

    // Only probe the disposable catalog session. A model change can replace
    // the complete option set, including removal of thought_level.
    async fn catalog(&mut self, initial: Config) -> Result<()> {
        let mut models = initial.models.clone();
        let mut config = initial.clone();
        for item in &mut models {
            let Some(model) = item["value"].as_str() else {
                continue;
            };
            if model != initial.model {
                match self.set("model", model).await {
                    Ok(next) => config = next,
                    Err("model") => continue,
                    Err(e) => return Err(e),
                }
            }
            let current = if model == initial.model {
                &initial
            } else {
                &config
            };
            item["levels"] = json!(current.levels);
            item["effort"] = json!(current.effort);
        }
        self.configure(&mut config, Some(&initial.model), initial.effort.as_deref())
            .await?;
        (self.emit)(json!({"type":"catalog","models":models}));
        Ok(())
    }

    async fn call(&mut self, method: &str, params: Value) -> Result<Value> {
        self.next += 1;
        let id = self.next;
        self.write(json!({"jsonrpc":"2.0","id":id,"method":method,"params":params}))
            .await?;
        loop {
            let mut line = vec![];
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
            if let Some(request) = msg["method"].as_str() {
                if let Some(request_id) = msg.get("id") {
                    let reply = if request == "session/request_permission" {
                        (self.emit)(json!({"type":"denied"}));
                        json!({"jsonrpc":"2.0","id":request_id,"result":{"outcome":{"outcome":"cancelled"}}})
                    } else {
                        json!({"jsonrpc":"2.0","id":request_id,"error":{"code":-32601,"message":"Method not found"}})
                    };
                    self.write(reply).await?;
                } else if request == "session/update"
                    && self.session.is_some()
                    && msg["params"]["sessionId"].as_str() == self.session.as_deref()
                {
                    let update = &msg["params"]["update"];
                    if update["sessionUpdate"] == "agent_message_chunk"
                        && update["content"]["type"] == "text"
                    {
                        if let Some(text) = update["content"]["text"].as_str() {
                            self.has_text |= !text.is_empty();
                            if let Some(recorder) = &self.recorder {
                                let _ = recorder
                                    .event(&ModelEvent::TextDelta(text.to_owned()))
                                    .await;
                                let _ = recorder.response_chunk(text.as_bytes()).await;
                            }
                            if !(self.emit)(json!({"type":"chunk","text":text})) {
                                return Err("closed");
                            }
                        }
                    }
                }
            } else if msg["id"] == id {
                if msg["error"]["code"] == -32000 {
                    return Err("auth");
                }
                if msg.get("error").is_some() {
                    return Err(method_error(method));
                }
                return msg.get("result").cloned().ok_or("protocol");
            }
        }
    }
}

fn method_error(method: &str) -> &'static str {
    match method {
        "authenticate" => "login",
        "logout" => "logout",
        "session/prompt" => "prompt",
        "session/set_config_option" => "model",
        "session/new" => "session",
        _ => "protocol",
    }
}

fn options(items: &Value, choices: &mut Vec<Value>) {
    for item in items.as_array().into_iter().flatten() {
        if let Some(value) = item["value"].as_str() {
            choices.push(json!({"value":value,"label":item["name"].as_str().unwrap_or(value)}));
        } else if item["options"].is_array() {
            options(&item["options"], choices);
        }
    }
}

#[derive(Clone, Default)]
struct Config {
    model: String,
    models: Vec<Value>,
    effort: Option<String>,
    levels: Vec<Value>,
}

impl Config {
    fn read(info: &Value) -> Self {
        let mut config = Self::default();
        for option in info["configOptions"].as_array().into_iter().flatten() {
            let current = option["currentValue"].as_str();
            match option["id"].as_str() {
                Some("model") => {
                    config.model = current.unwrap_or_default().to_owned();
                    options(&option["options"], &mut config.models);
                }
                Some("thought_level") => {
                    config.effort = current.map(str::to_owned);
                    options(&option["options"], &mut config.levels);
                }
                _ => {}
            }
        }
        config
    }
}

pub(super) async fn serve(
    input: impl AsyncWrite + Unpin,
    output: impl AsyncBufRead + Unpin,
    cwd: &Path,
    conversation: Conversation<'_>,
    emit: impl Fn(Value) -> bool,
) -> Result<()> {
    let mut client = Client {
        input,
        output,
        emit: &emit,
        next: 0,
        session: None,
        recorder: None,
        has_text: false,
    };
    let init = client.call("initialize",json!({
        "protocolVersion":1,"clientInfo":{"name":"crbyok","title":"CR BYOK","version":env!("CARGO_PKG_VERSION")},
        "clientCapabilities":{"fs":{"readTextFile":false,"writeTextFile":false},"terminal":false}
    })).await?;
    if init["protocolVersion"] != 1
        || !init["authMethods"]
            .as_array()
            .is_some_and(|a| a.iter().any(|m| m["id"] == "oauth-personal"))
    {
        return Err("protocol");
    }
    let cursor = matches!(conversation, Conversation::Cursor(_));
    let mut commands = match conversation {
        Conversation::Panel(commands) | Conversation::Cursor(commands) => commands,
        Conversation::Login => {
            // Do not accept an existing login in a freshly isolated directory.
            match client
                .call("session/new", json!({"cwd":cwd,"mcpServers":[]}))
                .await
            {
                Err("auth") => {}
                Ok(_) => return Err("isolation"),
                Err(code) => return Err(code),
            }
            client
                .call("authenticate", json!({"methodId":"oauth-personal"}))
                .await?;
            return Ok(());
        }
        Conversation::Catalog | Conversation::Status => {
            let info = client
                .call("session/new", json!({"cwd":cwd,"mcpServers":[]}))
                .await?;
            client.session = Some(info["sessionId"].as_str().ok_or("protocol")?.into());
            if matches!(conversation, Conversation::Status) {
                return Ok(());
            }
            return client.catalog(Config::read(&info)).await;
        }
        Conversation::Task(prompt, trace) => {
            let info = client
                .call("session/new", json!({"cwd":cwd,"mcpServers":[]}))
                .await?;
            client.session = Some(info["sessionId"].as_str().ok_or("protocol")?.into());
            let result = client
                .prompt(prompt, &Config::read(&info), trace.map(|t| *t))
                .await?;
            return if result["stopReason"] == "end_turn" {
                Ok(())
            } else {
                Err("incomplete")
            };
        }
    };
    let mut config = Config::default();
    loop {
        if client.session.is_none() {
            match client
                .call("session/new", json!({"cwd":cwd,"mcpServers":[]}))
                .await
            {
                Ok(info) => {
                    client.session = Some(info["sessionId"].as_str().ok_or("protocol")?.into());
                    config = Config::read(&info);
                }
                Err("auth") if cursor => return Err("auth"),
                Err("auth") => {
                    if !emit(json!({"type":"auth"})) {
                        return Ok(());
                    }
                    if !matches!(next(&mut commands).await?.0, Action::Login) {
                        return Err("auth");
                    }
                    client
                        .call("authenticate", json!({"methodId":"oauth-personal"}))
                        .await?;
                    continue;
                }
                Err(e) => return Err(e),
            }
        }
        if !emit(
            json!({"type":"ready","models":config.models,"model":config.model,"levels":config.levels,"effort":config.effort}),
        ) {
            return Ok(());
        }
        let (action, trace) = next(&mut commands).await?;
        match action {
            Action::Logout => {
                client.call("logout", json!({})).await?;
                emit(json!({"type":"signedOut"}));
                return Ok(());
            }
            Action::Model { model } if !cursor => {
                client.configure(&mut config, Some(&model), None).await?;
            }
            Action::Prompt {
                text,
                model,
                effort,
            } => {
                if cursor
                    && !config
                        .models
                        .iter()
                        .any(|c| c["value"].as_str() == model.as_deref())
                {
                    return Err("model");
                }
                client
                    .configure(&mut config, model.as_deref(), effort.as_deref())
                    .await?;
                match client.prompt(&text, &config, trace).await {
                    Err("auth") if cursor => return Err("auth"),
                    Err("auth") => {
                        client.session = None;
                    }
                    Err(e) => return Err(e),
                    Ok(result) => {
                        emit(json!({"type":"done","reason":result["stopReason"]}));
                    }
                }
            }
            _ => return Err("protocol"),
        }
    }
}

async fn next(commands: &mut mpsc::Receiver<Input>) -> Result<Input> {
    timeout(Duration::from_secs(1800), commands.recv())
        .await
        .map_err(|_| "timeout")?
        .ok_or("closed")
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::RefCell;

    #[tokio::test]
    async fn status_checks_session_without_login_model_changes_or_prompts() {
        for (reply, expected) in [
            (json!({"id":2,"result":{"sessionId":"test"}}), Ok(())),
            (json!({"id":2,"error":{"code":-32000}}), Err("auth")),
            (json!({"id":2,"error":{"code":-32603}}), Err("session")),
        ] {
            let init = json!({"id":1,"result":{"protocolVersion":1,"authMethods":[{"id":"oauth-personal"}]}});
            let input = format!("{init}\n{reply}\n");
            let mut sent = Vec::new();
            let result = serve(
                &mut sent,
                input.as_bytes(),
                Path::new("/work"),
                Conversation::Status,
                |_| panic!("unexpected event"),
            )
            .await;
            assert_eq!(result, expected);
            let sent = String::from_utf8(sent).unwrap();
            let methods = sent
                .lines()
                .map(|line| serde_json::from_str::<Value>(line).unwrap()["method"].clone())
                .collect::<Vec<_>>();
            assert_eq!(methods, ["initialize", "session/new"]);
        }
    }

    #[tokio::test]
    async fn discovery_switches_models_in_isolation_and_restores_defaults_without_prompts() {
        let init = json!({"protocolVersion":1,"authMethods":[{"id":"oauth-personal"}]});
        let first = json!({"sessionId":"s","configOptions":[
            {"id":"model","currentValue":"a","options":[{"value":"a"},{"value":"b"}]},
            {"id":"thought_level","currentValue":"high","options":[{"value":"low"},{"value":"high"}]}]});
        let second = json!({"configOptions":[{"id":"model","currentValue":"b","options":[{"value":"a"},{"value":"b"}]}]});
        let input = [init, first.clone(), second, first]
            .into_iter()
            .enumerate()
            .map(|(n, v)| format!("{}\n", json!({"id":n+1,"result":v})))
            .collect::<String>();
        let mut sent = vec![];
        let catalog = RefCell::new(Value::Null);
        serve(
            &mut sent,
            input.as_bytes(),
            Path::new("/work"),
            Conversation::Catalog,
            |e| {
                *catalog.borrow_mut() = e;
                true
            },
        )
        .await
        .unwrap();
        let event = catalog.into_inner();
        assert_eq!(event["models"][0]["effort"], "high");
        assert_eq!(event["models"][1]["levels"], json!([]));
        let sent = String::from_utf8(sent).unwrap();
        assert_eq!(sent.matches("session/set_config_option").count(), 2);
        assert!(!sent.contains("session/prompt"));
    }

    #[tokio::test]
    async fn validates_effort_after_model_switch_and_never_sends_unsupported_prompt() {
        let input=[
            json!({"id":1,"result":{"protocolVersion":1,"authMethods":[{"id":"oauth-personal"}]}}),
            json!({"id":2,"result":{"sessionId":"s","configOptions":[{"id":"model","currentValue":"a","options":[{"value":"a"},{"value":"b"}]},{"id":"thought_level","currentValue":"high","options":[{"value":"high"}]}]}}),
            json!({"id":3,"result":{"configOptions":[{"id":"model","currentValue":"b","options":[{"value":"b"}]}]}}),
        ].into_iter().map(|v|format!("{v}\n")).collect::<String>();
        let (tx, rx) = mpsc::channel(1);
        tx.try_send((
            Action::Prompt {
                text: "private".into(),
                model: Some("b".into()),
                effort: Some("high".into()),
            },
            None,
        ))
        .unwrap();
        let mut sent = vec![];
        let result = serve(
            &mut sent,
            input.as_bytes(),
            Path::new("/work"),
            Conversation::Cursor(rx),
            |_| true,
        )
        .await;
        assert_eq!(result, Err("effort"));
        assert!(!String::from_utf8(sent).unwrap().contains("private"));
    }

    #[tokio::test]
    async fn login_model_stream_permissions_and_logout_use_one_official_session() {
        let init = json!({"protocolVersion":1,"authMethods":[{"id":"oauth-personal"}]});
        let session = json!({"sessionId":"s","configOptions":[{"id":"model","currentValue":"a","options":[{"options":[{"name":"Model B","value":"b"}]}]}]});
        let messages = [
            json!({"id":1,"result":init}),
            json!({"id":2,"error":{"code":-32000,"message":"private"}}),
            json!({"id":3,"result":{}}),
            json!({"id":4,"result":session}),
            json!({"id":5,"result":{"configOptions":[{"id":"model","currentValue":"b","options":[{"value":"b"}]}]}}),
            json!({"id":6,"method":"session/request_permission","params":{}}),
            json!({"method":"session/update","params":{"sessionId":"other","update":{"sessionUpdate":"agent_message_chunk","content":{"type":"text","text":"wrong"}}}}),
            json!({"method":"session/update","params":{"sessionId":"s","update":{"sessionUpdate":"agent_message_chunk","content":{"type":"text","text":"hello"}}}}),
            json!({"id":6,"result":{"stopReason":"end_turn"}}),
            json!({"id":7,"result":{}}),
        ];
        let input = messages
            .iter()
            .map(|v| format!("{v}\n"))
            .collect::<String>();
        let (tx, rx) = mpsc::channel(3);
        for action in [
            Action::Login,
            Action::Prompt {
                text: "hi".into(),
                model: Some("b".into()),
                effort: None,
            },
            Action::Logout,
        ] {
            tx.try_send((action, None)).unwrap();
        }
        let mut sent = vec![];
        let events = RefCell::new(Vec::new());
        serve(
            &mut sent,
            input.as_bytes(),
            Path::new("/work"),
            Conversation::Panel(rx),
            |event| {
                events.borrow_mut().push(event);
                true
            },
        )
        .await
        .unwrap();
        let sent: Vec<Value> = std::str::from_utf8(&sent)
            .unwrap()
            .lines()
            .map(|s| serde_json::from_str(s).unwrap())
            .collect();
        assert_eq!(sent[2]["params"], json!({"methodId":"oauth-personal"}));
        assert_eq!(
            sent[4]["params"],
            json!({"sessionId":"s","configId":"model","value":"b"})
        );
        assert_eq!(
            sent[5]["params"],
            json!({"sessionId":"s","prompt":[{"type":"text","text":"hi"}]})
        );
        assert_eq!(sent[6]["result"]["outcome"]["outcome"], "cancelled");
        assert_eq!(sent[7]["method"], "logout");
        let events = events.into_inner();
        assert_eq!(
            events
                .iter()
                .map(|v| v["type"].as_str().unwrap())
                .collect::<Vec<_>>(),
            [
                "auth",
                "ready",
                "denied",
                "chunk",
                "done",
                "ready",
                "signedOut"
            ]
        );
        assert_eq!(events[3]["text"], "hello");
        assert_eq!(events[5]["model"], "b");
    }
}

#[cfg(test)]
mod delegation_tests {
    use super::*;
    use std::cell::RefCell;

    #[tokio::test]
    async fn one_task_uses_one_fresh_session_and_only_its_prompt() {
        let events = RefCell::new(vec![]);
        let replies = concat!(
            r#"{"id":1,"result":{"protocolVersion":1,"authMethods":[{"id":"oauth-personal"}]}}"#,
            "\n",
            r#"{"id":2,"result":{"sessionId":"child"}}"#,
            "\n",
            r#"{"method":"session/update","params":{"sessionId":"desktop","update":{"sessionUpdate":"agent_message_chunk","content":{"type":"text","text":"private"}}}}"#,
            "\n",
            r#"{"method":"session/update","params":{"sessionId":"child","update":{"sessionUpdate":"agent_message_chunk","content":{"type":"text","text":"answer"}}}}"#,
            "\n",
            r#"{"id":3,"result":{"stopReason":"end_turn"}}"#,
            "\n",
        );
        let mut sent = vec![];
        serve(
            &mut sent,
            replies.as_bytes(),
            Path::new("/isolated"),
            Conversation::Task("review this", None),
            |e| {
                events.borrow_mut().push(e);
                true
            },
        )
        .await
        .unwrap();
        let requests: Vec<Value> = std::str::from_utf8(&sent)
            .unwrap()
            .lines()
            .map(|s| serde_json::from_str(s).unwrap())
            .collect();
        assert_eq!(requests.len(), 3);
        assert_eq!(requests[1]["params"]["mcpServers"], json!([]));
        assert_eq!(
            requests[2]["params"],
            json!({"sessionId":"child","prompt":[{"type":"text","text":"review this"}]})
        );
        assert_eq!(
            events.into_inner(),
            [json!({"type":"chunk","text":"answer"})]
        );
    }

    #[tokio::test]
    async fn delegated_task_never_initiates_browser_sign_in() {
        let mut sent = vec![];
        let replies = concat!(
            r#"{"id":1,"result":{"protocolVersion":1,"authMethods":[{"id":"oauth-personal"}]}}"#,
            "\n",
            r#"{"id":2,"error":{"code":-32000}}"#,
            "\n",
        );
        let result = serve(
            &mut sent,
            replies.as_bytes(),
            Path::new("/work"),
            Conversation::Task("hello", None),
            |_| panic!("unexpected UI event"),
        )
        .await;
        assert_eq!(result, Err("auth"));
        assert_eq!(std::str::from_utf8(&sent).unwrap().lines().count(), 2);
    }
}
