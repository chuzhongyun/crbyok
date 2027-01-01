//! A foreground Task handled by the official local agent, never by a model route.
use super::{
    runtime::{now_ms, CursorToolRuntime, ExecContext},
    tool_call_dispatch::ToolStart,
    tool_call_result::{self, ToolResultSender},
};
use crate::{
    model::{ToolCall, ToolDefinition},
    plugin::agent::Kind,
    tasks::TaskGroup,
    Result,
};
use serde_json::Value;

#[cfg(test)]
const NAME: &str = "antigravity";

pub(crate) fn advertise(task: &mut ToolDefinition, agent: Kind) -> bool {
    let name = agent.command();
    let Some(kind) = task.parameters.pointer_mut("/properties/subagent_type") else {
        return false;
    };
    let Some(types) = kind["enum"].as_array_mut() else {
        return false;
    };
    if !types.iter().any(|value| value == name) {
        types.push(Value::from(name));
        kind["description"] = Value::from("Choose a subagent from the listed types.");
        let vendor = match agent {
            Kind::Antigravity => "Google",
            Kind::Codex => "OpenAI",
        };
        task.description.push_str(&format!("\n\n{}: when the user explicitly requests {vendor} {}, use subagent_type={name} with a description and a self-contained prompt. Only the prompt is sent to {vendor}. Include the relevant excerpts, never secrets. The agent has no access to this workspace or chat history. Use a new local foreground task, without model, resume, or attachments. It returns a final report.",agent.name(),agent.name()));
    }
    true
}

fn requested_agent(call: &ToolCall) -> Option<Kind> {
    if !call.name.eq_ignore_ascii_case("Task") {
        return None;
    }
    let name = call.arguments["subagent_type"].as_str()?.trim();
    Kind::ALL
        .into_iter()
        .find(|kind| name.eq_ignore_ascii_case(kind.command()))
}

pub(super) fn matches(call: &ToolCall) -> bool {
    requested_agent(call).is_some()
}

fn prompt(call: &ToolCall) -> std::result::Result<&str, &'static str> {
    let args = &call.arguments;
    if args["run_in_background"] == true
        || args["interrupt"] == true
        || args["resume"].as_str().is_some_and(|s| !s.is_empty())
        || args["file_attachments"]
            .as_array()
            .is_some_and(|items| !items.is_empty())
        || args["environment"].as_str().is_some_and(|s| s != "local")
        || args["model"]
            .as_str()
            .is_some_and(|s| !s.is_empty() && s != "inherit")
    {
        return Err("This agent accepts only a new local foreground Task with text, without a model, attachments, interrupt or resume.");
    }
    args["prompt"]
        .as_str()
        .filter(|s| !s.trim().is_empty() && s.len() <= 256 * 1024)
        .ok_or("This agent needs a self-contained task prompt up to 256 KiB.")
}

pub(super) fn start(
    runtime: &CursorToolRuntime,
    results: &ToolResultSender,
    call: &ToolCall,
    context: &ExecContext,
    tasks: &TaskGroup,
) -> Result<ToolStart> {
    let started = now_ms();
    let failure = |message: &str| -> Result<ToolStart> {
        Ok(ToolStart {
            messages: vec![],
            completion: Some(tool_call_result::task(call, started, Err(message.into()))?),
        })
    };
    let Some(kind) = requested_agent(call) else {
        return failure("Unknown local agent.");
    };
    let Some(delegate) = context
        .agents
        .iter()
        .find(|a| a.kind() == kind)
        .filter(|_| context.allow_subagents && !context.task_disabled(call))
        .cloned()
    else {
        return failure(&format!(
            "Enable Cursor subagent access in the CR BYOK {} plugin and sign in.",
            kind.name()
        ));
    };
    let prompt = match prompt(call) {
        Ok(text) => text.to_owned(),
        Err(message) => return failure(message),
    };
    let results = results.clone();
    let call = call.clone();
    let conversation = context.conversation_id.clone();
    let cancel = runtime.local_cancel.lock().clone();
    let shutdown = tasks.cancellation();
    tasks.spawn("cursor.agent", async move {
        let outcome = tokio::select! {
            biased;
            _=cancel.cancelled()=>return,
            _=shutdown.cancelled()=>return,
            result=delegate.execute(&prompt, &conversation)=>result,
        };
        match tool_call_result::task(&call, started, outcome) {
            Ok(done) => results.send(done).await,
            Err(error) => results.send_error(error).await,
        }
    });
    Ok(ToolStart {
        messages: vec![],
        completion: None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::cursor::{
        prompting::{PromptAssets, PromptCompiler},
        protocol::proto::agent::v1 as pb,
    };
    use serde_json::json;

    #[test]
    fn task_schema_is_stable_and_does_not_mutate_the_builtin() {
        let compiler = PromptCompiler::new(PromptAssets::embedded().unwrap());
        let base = compiler.builtin_tool("Task").unwrap();
        let mut task = base.clone();
        assert!(advertise(&mut task, Kind::Antigravity));
        let copy = task.clone();
        assert!(advertise(&mut task, Kind::Antigravity));
        assert_eq!(task, copy);
        assert_eq!(compiler.builtin_tool("Task").unwrap(), base);
        let types = task.parameters["properties"]["subagent_type"]["enum"]
            .as_array()
            .unwrap();
        assert_eq!(types.last().unwrap(), NAME);
        assert_eq!(
            &types[..types.len() - 1],
            base.parameters["properties"]["subagent_type"]["enum"]
                .as_array()
                .unwrap()
        );
    }

    #[test]
    fn delegated_result_is_a_completed_foreground_task() {
        let mut call = ToolCall {
            index: 0,
            call_id: "a".into(),
            model_call_id: "b".into(),
            name: "Task".into(),
            arguments_text: "{}".into(),
            argument_error: None,
            arguments: json!({"subagent_type":NAME,"prompt":"review","description":"Review"}),
        };
        assert!(matches(&call));
        assert_eq!(requested_agent(&call), Some(Kind::Antigravity));
        call.arguments["subagent_type"] = json!("codex");
        assert_eq!(requested_agent(&call), Some(Kind::Codex));
        assert_eq!(prompt(&call), Ok("review"));
        let result = tool_call_result::task(&call, now_ms(), Ok("report".into())).unwrap();
        assert_eq!(result.result().content, "report");
        let Some(pb::tool_call::Tool::TaskToolCall(tool)) = &result.tool_call().tool else {
            panic!()
        };
        let Some(pb::task_result::Result::Success(success)) =
            tool.result.as_ref().and_then(|r| r.result.as_ref())
        else {
            panic!()
        };
        assert!(!success.is_background);
        assert_eq!(success.result_suffix.as_deref(), Some("report"));
        for (key, value) in [
            ("model", json!("gpt")),
            ("resume", json!("abc")),
            ("run_in_background", json!(true)),
            ("environment", json!("cloud")),
            ("file_attachments", json!(["file"])),
        ] {
            call.arguments[key] = value;
            assert!(prompt(&call).is_err());
            call.arguments.as_object_mut().unwrap().remove(key);
        }
    }
}
