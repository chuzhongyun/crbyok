//! Compiles rules, skills, MCP metadata, and environment context.
use std::{
    collections::{BTreeMap, HashMap, HashSet},
    path::Path,
};

use prost::Message;
use serde_json::Value;

use crate::{
    cursor::{
        protocol::proto::agent::v1 as pb, services::context_sync::RequestContextSynchronizer,
        tools::runtime::McpRoute,
    },
    model::{normalize_tool_name, ToolDefinition},
    storage::BlobId,
    Error, Result,
};

pub async fn hydrate(
    request: &pb::AgentRunRequest,
    context_sync: &RequestContextSynchronizer,
) -> Result<pb::RequestContext> {
    let mut context = request_context(request).cloned().unwrap_or_default();
    let Some(parts) = request
        .action
        .as_ref()
        .and_then(|action| action.request_context_parts.as_ref())
    else {
        if is_background_completion(request) || crate::cursor::goal::is_continuation(request) {
            return context_sync
                .load(request.conversation_id.as_deref().unwrap_or_default())
                .await;
        }
        return Ok(context);
    };

    if let Some(current) = context_sync
        .refresh_if_missing(
            parts,
            request.conversation_id.as_deref().unwrap_or_default(),
        )
        .await?
    {
        context.rules = current.rules;
        context.non_file_rules = current.non_file_rules;
        context.cloud_rule = current.cloud_rule;
        context.agent_skills = current.agent_skills;
        context.skill_options = current.skill_options;
        context.custom_subagents = current.custom_subagents;
        context.tools = current.tools;
        context.mcp_instructions = current.mcp_instructions;
        context.mcp_file_system_options = current.mcp_file_system_options;
        context.mcp_meta_tool_options = current.mcp_meta_tool_options;
        return Ok(context);
    }

    if let Some(part) = decode_part::<pb::RequestContextRulesPart>(
        "rules",
        &parts.rules_blob_id,
        parts.rules_byte_length,
        context_sync,
    )
    .await?
    {
        context.rules = part.rules;
        context.non_file_rules = part.non_file_rules;
        context.cloud_rule = part.cloud_rule;
    }
    if let Some(part) = decode_part::<pb::RequestContextSkillsPart>(
        "skills",
        &parts.skills_blob_id,
        parts.skills_byte_length,
        context_sync,
    )
    .await?
    {
        context.agent_skills = part.agent_skills;
        context.skill_options = part.skill_options;
    }
    if let Some(part) = decode_part::<pb::RequestContextSubagentsPart>(
        "subagents",
        &parts.subagents_blob_id,
        parts.subagents_byte_length,
        context_sync,
    )
    .await?
    {
        context.custom_subagents = part.custom_subagents;
    }
    if let Some(part) = decode_part::<pb::RequestContextMcpsPart>(
        "MCP",
        &parts.mcps_blob_id,
        parts.mcps_byte_length,
        context_sync,
    )
    .await?
    {
        context.tools = part.tools;
        context.mcp_instructions = part.mcp_instructions;
        context.mcp_file_system_options = part.mcp_file_system_options;
        context.mcp_meta_tool_options = part.mcp_meta_tool_options;
    }
    Ok(context)
}

fn is_background_completion(request: &pb::AgentRunRequest) -> bool {
    matches!(
        request
            .action
            .as_ref()
            .and_then(|action| action.action.as_ref()),
        Some(pb::conversation_action::Action::BackgroundTaskCompletionAction(_))
    )
}

async fn decode_part<T: Message + Default>(
    name: &str,
    raw_id: &[u8],
    expected_length: u32,
    context_sync: &RequestContextSynchronizer,
) -> Result<Option<T>> {
    if raw_id.is_empty() {
        if expected_length != 0 {
            return Err(Error::Protocol(format!(
                "{name} context has a byte length but no BlobID"
            )));
        }
        return Ok(None);
    }
    let id = BlobId::from_bytes(raw_id)?;
    let data = context_sync.get(&id).await?.ok_or_else(|| {
        Error::Protocol(format!(
            "{name} context Blob is missing: {}",
            id.to_base64()
        ))
    })?;
    if data.len() != expected_length as usize {
        return Err(Error::Protocol(format!(
            "{name} context Blob length mismatch: expected {expected_length}, got {}",
            data.len()
        )));
    }
    T::decode(data.as_slice())
        .map(Some)
        .map_err(|error| Error::Protocol(format!("invalid {name} context Blob: {error}")))
}

/// 把本地 md 规则目录(rules 服务的存储)合并进请求上下文,
/// 使 BYOK 运行在 IDE 未携带这些规则时也能消费它们。
/// 与 IDE 已发规则按内容去重;读取失败只告警,不影响运行。
pub fn merge_local_rules(context: &mut pb::RequestContext, rules_dir: &Path) {
    let records = match crate::cursor::services::knowledge::RuleStore::open(rules_dir.into())
        .and_then(|store| store.list())
    {
        Ok(records) => records,
        Err(error) => {
            tracing::warn!(%error, "cannot read local rules; continuing without them");
            return;
        }
    };
    let existing = context
        .rules
        .iter()
        .chain(context.non_file_rules.iter())
        .map(|rule| rule.content.trim().to_owned())
        .chain(context.cloud_rule.iter().map(|rule| rule.trim().to_owned()))
        .collect::<HashSet<_>>();
    for record in records {
        if record.knowledge.trim().is_empty() || existing.contains(record.knowledge.trim()) {
            continue;
        }
        context.non_file_rules.push(pb::CursorRule {
            content: record.knowledge,
            ..Default::default()
        });
    }
}

pub fn request_context(request: &pb::AgentRunRequest) -> Option<&pb::RequestContext> {
    let action = request.action.as_ref()?;
    action
        .request_context_parts
        .as_ref()
        .and_then(|parts| parts.dynamic_context.as_ref())
        .or_else(|| match action.action.as_ref()? {
            pb::conversation_action::Action::UserMessageAction(action) => {
                action.request_context.as_ref()
            }
            pb::conversation_action::Action::ExecutePlanAction(action) => {
                action.request_context.as_ref()
            }
            _ => None,
        })
}

pub fn compile_context(context: &pb::RequestContext, today: &str) -> String {
    let mut sections = Vec::new();
    let mut transcripts = None;
    if let Some(env) = &context.env {
        let workspace = env
            .workspace_paths
            .first()
            .map(|value| value.trim())
            .filter(|value| !value.is_empty())
            .unwrap_or("unknown");
        let repo = context
            .git_repos
            .iter()
            .find(|repo| workspace != "unknown" && paths_equivalent(&repo.path, workspace));
        let mut user_info = format!(
            "<user_info>\nOS Version: {}\n\nShell: {}\n\nWorkspace Path: {}\n\nIs directory a git repo: {}\n\nTerminals folder: {}",
            env.os_version,
            env.shell,
            workspace,
            repo.map(|repo| format!("Yes, at {}", repo.path))
                .unwrap_or_else(|| "No".into()),
            env.terminals_folder,
        );
        if let Some(stores) = compile_mounted_agent_stores(&env.mounted_agent_stores) {
            user_info.push_str("\n\n");
            user_info.push_str(&stores);
        }
        user_info.push_str(&format!(
            "\n\nToday's date: {}\n\nNote: Prefer using absolute paths over relative paths as tool call args when possible.\n</user_info>",
            today,
        ));
        sections.push(user_info);
        if !env.agent_transcripts_folder.is_empty() {
            transcripts = Some(format!(
                "<agent_transcripts>\nAgent transcripts (past chats) live in {}. They have names like <uuid>.jsonl, cite parent chat transcripts to the user as [<title for chat <=6 words>\n](<uuid excluding .jsonl>). Don't discuss the folder structure.\n</agent_transcripts>",
                env.agent_transcripts_folder
            ));
        }
    }
    sections.extend(context.git_repos.iter().map(|repo| {
        format!(
            "<git_status>\nThis is the git status at the start of the conversation. Note that this status is a snapshot in time, and will not update during the conversation.\n\n\nGit repo: {}\n\n```\n{}\n```\n</git_status>",
            repo.path, repo.status
        )
    }));
    sections.extend(transcripts);
    let skill_contents = context
        .agent_skills
        .iter()
        .map(|skill| skill.content.as_str())
        .filter(|content| !content.is_empty())
        .collect::<HashSet<_>>();
    let mut seen_workspace_rules = HashSet::new();
    let workspace_rules = context
        .rules
        .iter()
        .filter(|rule| {
            let trimmed = rule.content.trim();
            !trimmed.is_empty()
                && !is_skill_rule(rule)
                && !skill_contents.contains(rule.content.as_str())
                && seen_workspace_rules.insert(trimmed)
        })
        .map(|rule| {
            let path = rule.full_path.trim();
            if path.is_empty() {
                format!(
                    "<always_applied_workspace_rule>\n{}\n</always_applied_workspace_rule>",
                    rule.content
                )
            } else {
                format!(
                    "<always_applied_workspace_rule path=\"{}\">\n{}\n</always_applied_workspace_rule>",
                    xml(path),
                    rule.content
                )
            }
        })
        .collect::<Vec<_>>();
    let mut seen_user_rules = HashSet::new();
    let mut user_rules = context
        .non_file_rules
        .iter()
        .filter(|rule| {
            let trimmed = rule.content.trim();
            !trimmed.is_empty()
                && !is_skill_rule(rule)
                && !skill_contents.contains(rule.content.as_str())
                && seen_user_rules.insert(trimmed)
        })
        .map(|rule| format!("<user_rule>\n{}\n</user_rule>", rule.content))
        .collect::<Vec<_>>();
    user_rules.extend(
        context
            .cloud_rule
            .iter()
            .filter(|rule| {
                let trimmed = rule.trim();
                !trimmed.is_empty() && seen_user_rules.insert(trimmed)
            })
            .map(|rule| format!("<user_rule>\n{rule}\n</user_rule>")),
    );
    if !workspace_rules.is_empty() || !user_rules.is_empty() {
        let mut rule_blocks = Vec::new();
        if !workspace_rules.is_empty() {
            rule_blocks.push(format!(
                "<always_applied_workspace_rules description=\"These are workspace-level rules that the agent must always follow.\">\n{}\n</always_applied_workspace_rules>",
                workspace_rules.join("\n")
            ));
        }
        if !user_rules.is_empty() {
            rule_blocks.push(format!(
                "<user_rules description=\"These are rules set by the user that you should follow if appropriate.\">\n{}\n</user_rules>",
                user_rules.join("\n")
            ));
        }
        sections.push(format!("<rules>\n{}\n</rules>", rule_blocks.join("\n\n")));
    }
    let skills = context
        .agent_skills
        .iter()
        .filter(|skill| !skill.disable_model_invocation)
        .map(|skill| {
            format!(
                "<agent_skill fullPath=\"{}\">{}</agent_skill>",
                xml(&skill.full_path),
                xml(&skill.description),
            )
        })
        .collect::<Vec<_>>();
    if !skills.is_empty() {
        sections.push(format!(
            "<agent_skills>\nWhen users ask you to perform tasks, check if any of the available skills below can help complete the task more effectively. To use a skill, read the skill file at the provided absolute path using the Read tool, then follow its instructions.\n<available_skills>\n{}\n</available_skills>\n</agent_skills>",
            skills.join("\n")
        ));
    }
    let subagents = context
        .custom_subagents
        .iter()
        .map(|agent| {
            format!(
                "<subagent name=\"{}\">{}</subagent>",
                xml(&agent.name),
                agent.description
            )
        })
        .collect::<Vec<_>>();
    if !subagents.is_empty() {
        sections.push(format!(
            "<subagents>\n{}\n</subagents>",
            subagents.join("\n")
        ));
    }
    {
        let compact = mcp_catalog_is_compact(context);
        let servers = context
            .mcp_meta_tool_options
            .as_ref()
            .into_iter()
            .flat_map(|options| &options.mcp_descriptors)
            .filter_map(|server| compile_mcp_descriptor(server, compact))
            .collect::<Vec<_>>();
        if !servers.is_empty() {
            if compact {
                sections.push(format!(
                    "<mcp_meta_tools>\nThe following MCP tools are available in compact index form to preserve context budget. Before calling a tool with CallMcpTool, call GetMcpTools with its server identifier and tool name to inspect its input schema.\n<mcp_meta_tool_servers>\n{}\n</mcp_meta_tool_servers>\n</mcp_meta_tools>",
                    servers.join("\n")
                ));
            } else {
                sections.push(format!(
                    "<mcp_meta_tools>\nThe following MCP tools are available. Call a listed tool directly with CallMcpTool without calling GetMcpTools first. If a call returns an error, use it to correct the arguments or authentication and retry when appropriate.\n<mcp_meta_tool_servers>\n{}\n</mcp_meta_tool_servers>\n</mcp_meta_tools>",
                    servers.join("\n")
                ));
            }
        }
    }
    sections.join("\n\n")
}

/// Estimated character threshold (~8,000 tokens) above which `<mcp_meta_tools>`
/// switches to compact index mode so huge MCP schemas cannot cause unrecoverable
/// context overflow during compaction.
const MCP_COMPACT_CHAR_THRESHOLD: usize = 32_000;
const MCP_COMPACT_DESC_MAX_CHARS: usize = 120;

pub fn mcp_catalog_is_compact(context: &pb::RequestContext) -> bool {
    let Some(options) = context.mcp_meta_tool_options.as_ref() else {
        return false;
    };
    let mut total_bytes = 0_usize;
    for server in &options.mcp_descriptors {
        if server.server_identifier.trim().is_empty() {
            continue;
        }
        total_bytes += server.server_identifier.len() + server.server_name.len();
        for tool in &server.tools {
            if tool.tool_name.trim().is_empty() {
                continue;
            }
            total_bytes += tool.tool_name.len() + 64;
            if let Some(path) = tool.definition_path.as_deref() {
                total_bytes += path.len();
            }
            if let Some(desc) = tool.description.as_deref() {
                total_bytes += desc.len();
            }
            if let Some(schema) = mcp_input_schema(tool) {
                total_bytes += schema.len();
            }
            if total_bytes > MCP_COMPACT_CHAR_THRESHOLD {
                return true;
            }
        }
    }
    false
}

fn clip_compact_description(raw: &str) -> String {
    let single_line = raw.split_whitespace().collect::<Vec<_>>().join(" ");
    if single_line.chars().count() <= MCP_COMPACT_DESC_MAX_CHARS {
        return single_line;
    }
    let truncated: String = single_line
        .chars()
        .take(MCP_COMPACT_DESC_MAX_CHARS)
        .collect();
    format!("{truncated}…")
}

fn compile_mcp_descriptor(server: &pb::McpDescriptor, compact: bool) -> Option<String> {
    if server.server_identifier.trim().is_empty() {
        return None;
    }
    let tools = server
        .tools
        .iter()
        .filter(|tool| !tool.tool_name.trim().is_empty())
        .map(|tool| {
            let mut lines = vec![format!("<mcp_tool name=\"{}\">", xml(&tool.tool_name))];
            if compact {
                if let Some(description) = tool
                    .description
                    .as_deref()
                    .filter(|value| !value.trim().is_empty())
                {
                    lines.push(format!(
                        "<description>{}</description>",
                        xml(&clip_compact_description(description))
                    ));
                }
            } else {
                if let Some(path) = tool
                    .definition_path
                    .as_deref()
                    .filter(|value| !value.trim().is_empty())
                {
                    lines.push(format!("<definition_path>{}</definition_path>", xml(path)));
                }
                if let Some(description) = tool
                    .description
                    .as_deref()
                    .filter(|value| !value.trim().is_empty())
                {
                    lines.push(format!("<description>{}</description>", xml(description)));
                }
                if let Some(schema) = mcp_input_schema(tool) {
                    lines.push(format!("<input_schema>{}</input_schema>", xml(&schema)));
                }
            }
            lines.push("</mcp_tool>".into());
            lines.join("\n")
        })
        .collect::<Vec<_>>();
    if tools.is_empty() {
        return None;
    }
    Some(format!(
        "<mcp_meta_tool_server name=\"{}\" identifier=\"{}\">\n<tools>\n{}\n</tools>\n</mcp_meta_tool_server>",
        xml(if server.server_name.trim().is_empty() {
            &server.server_identifier
        } else {
            &server.server_name
        }),
        xml(&server.server_identifier),
        tools.join("\n"),
    ))
}

fn mcp_input_schema(tool: &pb::McpToolDescriptor) -> Option<String> {
    tool.input_schema_json
        .as_deref()
        .filter(|value| !value.trim().is_empty())
        .map(|value| {
            serde_json::from_str::<Value>(value)
                .map(|value| value.to_string())
                .unwrap_or_else(|_| value.to_string())
        })
        .or_else(|| {
            tool.input_schema
                .as_ref()
                .map(prost_value)
                .map(|value| value.to_string())
        })
}

pub fn meta_mcp_routes(context: &pb::RequestContext) -> HashMap<(String, String), McpRoute> {
    context
        .mcp_meta_tool_options
        .as_ref()
        .into_iter()
        .flat_map(|options| &options.mcp_descriptors)
        .filter(|server| !server.server_identifier.trim().is_empty())
        .flat_map(|server| {
            server.tools.iter().filter_map(move |tool| {
                if tool.tool_name.trim().is_empty() {
                    return None;
                }
                let provider_identifier = if server.server_name.trim().is_empty() {
                    server.server_identifier.clone()
                } else {
                    server.server_name.clone()
                };
                Some((
                    (server.server_identifier.clone(), tool.tool_name.clone()),
                    McpRoute {
                        name: format!("{}-{}", server.server_identifier, tool.tool_name),
                        provider_identifier,
                        tool_name: tool.tool_name.clone(),
                        description: tool.description.clone().unwrap_or_default(),
                    },
                ))
            })
        })
        .collect()
}

fn is_skill_rule(rule: &pb::CursorRule) -> bool {
    Path::new(&rule.full_path)
        .file_name()
        .and_then(|name| name.to_str())
        .is_some_and(|name| name.eq_ignore_ascii_case("SKILL.md"))
}

pub fn selected_context(user: &pb::UserMessage) -> Option<String> {
    let selected = user.selected_context.as_ref()?;
    let mut sections = selected.extra_context.clone();
    sections.extend(
        selected
            .files
            .iter()
            .map(|file| format!("<file path=\"{}\">\n{}\n</file>", file.path, file.content)),
    );
    sections.extend(
        selected
            .code_selections
            .iter()
            .map(|value| format!("<code path=\"{}\">\n{}\n</code>", value.path, value.content)),
    );
    sections.extend(selected.terminals.iter().map(|value| {
        format!(
            "<terminal title=\"{}\">\n{}\n</terminal>",
            value.title.as_deref().unwrap_or_default(),
            value.content
        )
    }));
    sections.extend(selected.terminal_selections.iter().map(|value| {
        format!(
            "<terminal_selection title=\"{}\">\n{}\n</terminal_selection>",
            value.title.as_deref().unwrap_or_default(),
            value.content
        )
    }));
    sections.extend(selected.cursor_rules.iter().filter_map(|value| {
        value.rule.as_ref().map(|rule| {
            format!(
                "<rule path=\"{}\">\n{}\n</rule>",
                rule.full_path, rule.content
            )
        })
    }));
    sections.extend(selected.cursor_commands.iter().map(|value| {
        format!(
            "<command name=\"{}\">\n{}\n</command>",
            value.name, value.content
        )
    }));
    sections.extend(selected.selected_skills.iter().map(|value| {
        format!(
            "<skill path=\"{}\">\n{}\n{}\n</skill>",
            value.full_path, value.description, value.content
        )
    }));
    sections.extend(selected.external_links.iter().map(|value| {
        format!(
            "External link: {}{}",
            value.url,
            value
                .pdf_content
                .as_deref()
                .map(|content| format!("\n{content}"))
                .unwrap_or_default()
        )
    }));
    Some(sections.join("\n\n"))
}

pub fn dynamic_mcp(
    request: &pb::AgentRunRequest,
    context: &pb::RequestContext,
) -> Result<BTreeMap<String, (pb::McpToolDefinition, ToolDefinition)>> {
    let direct = request
        .mcp_tools
        .iter()
        .flat_map(|tools| tools.mcp_tools.iter());
    let contextual = context.tools.iter();
    let mut output: BTreeMap<String, (pb::McpToolDefinition, ToolDefinition)> = BTreeMap::new();
    for wire in direct.chain(contextual) {
        if wire.name.is_empty() {
            return Err(Error::Protocol(
                "MCP tool definition is missing name".into(),
            ));
        }
        let name = normalize_tool_name(&wire.name);
        let existing = output.get(&name);
        if let Some((first, _)) = existing {
            if first.name != wire.name
                || first.provider_identifier != wire.provider_identifier
                || first.tool_name != wire.tool_name
            {
                return Err(Error::Protocol(format!(
                    "conflicting MCP tool routes: {name}"
                )));
            }
            // A context descriptor may repeat a complete request definition without its schema.
            if wire.input_schema.is_none()
                && wire
                    .input_schema_json
                    .as_deref()
                    .is_none_or(|s| s.trim().is_empty())
            {
                continue;
            }
        }
        let parameters = match wire.input_schema_json.as_deref() {
            Some(json) if !json.trim().is_empty() => serde_json::from_str(json)?,
            _ => prost_value(wire.input_schema.as_ref().ok_or_else(|| {
                Error::Protocol(format!("MCP tool {} is missing input schema", wire.name))
            })?),
        };
        let parameters = normalize_mcp_parameters(&wire.name, parameters)?;
        if let Some((_, first)) = existing {
            if first.parameters != parameters {
                return Err(Error::Protocol(format!(
                    "conflicting MCP tool schemas: {name}"
                )));
            }
            continue;
        }
        let definition = ToolDefinition {
            name: name.clone(),
            description: wire.description.clone(),
            parameters,
        };
        output.insert(name, (wire.clone(), definition));
    }
    Ok(output)
}

fn normalize_mcp_parameters(tool_name: &str, mut parameters: Value) -> Result<Value> {
    let schema = parameters
        .as_object_mut()
        .ok_or_else(|| invalid_mcp_parameters(tool_name))?;
    match schema.get("type") {
        Some(Value::String(schema_type)) if schema_type == "object" => return Ok(parameters),
        Some(_) => return Err(invalid_mcp_parameters(tool_name)),
        None => {}
    }
    let object_only_union = ["anyOf", "oneOf"].into_iter().any(|keyword| {
        schema
            .get(keyword)
            .and_then(Value::as_array)
            .is_some_and(|branches| {
                !branches.is_empty()
                    && branches.iter().all(|branch| {
                        branch
                            .as_object()
                            .and_then(|branch| branch.get("type"))
                            .and_then(Value::as_str)
                            == Some("object")
                    })
            })
    });
    if !object_only_union {
        return Err(invalid_mcp_parameters(tool_name));
    }
    // OpenAI-compatible function schemas (and the corresponding schema
    // validators used by other providers) require the root schema to declare
    // an object type. Cursor's app-control MCP sometimes sends an object-only
    // `anyOf`/`oneOf` schema without that root annotation. Preserve the union
    // while adding the annotation to the model-facing copy.
    schema.insert("type".into(), Value::String("object".into()));
    Ok(parameters)
}

fn invalid_mcp_parameters(tool_name: &str) -> Error {
    Error::Protocol(format!(
        "MCP tool {tool_name} input schema must describe an object"
    ))
}

fn prost_value(value: &prost_types::Value) -> Value {
    use prost_types::value::Kind;
    match value.kind.as_ref() {
        None | Some(Kind::NullValue(_)) => Value::Null,
        Some(Kind::NumberValue(value)) => serde_json::Number::from_f64(*value)
            .map(Value::Number)
            .unwrap_or(Value::Null),
        Some(Kind::StringValue(value)) => Value::String(value.clone()),
        Some(Kind::BoolValue(value)) => Value::Bool(*value),
        Some(Kind::StructValue(value)) => Value::Object(
            value
                .fields
                .iter()
                .map(|(key, value)| (key.clone(), prost_value(value)))
                .collect(),
        ),
        Some(Kind::ListValue(value)) => {
            Value::Array(value.values.iter().map(prost_value).collect())
        }
    }
}

fn paths_equivalent(left: &str, right: &str) -> bool {
    normalize_path_for_comparison(left) == normalize_path_for_comparison(right)
}

fn normalize_path_for_comparison(value: &str) -> String {
    let mut normalized = value.trim().replace('\\', "/");
    while normalized.len() > 1 && normalized.ends_with('/') {
        let is_windows_drive_root = normalized.len() == 3
            && normalized.as_bytes()[1] == b':'
            && normalized.as_bytes()[0].is_ascii_alphabetic();
        if is_windows_drive_root {
            break;
        }
        normalized.pop();
    }
    if normalized.len() >= 2
        && normalized.as_bytes()[1] == b':'
        && normalized.as_bytes()[0].is_ascii_alphabetic()
    {
        let mut chars = normalized.chars();
        if let Some(drive) = chars.next() {
            normalized = format!("{}{}", drive.to_ascii_lowercase(), chars.as_str());
        }
    }
    normalized
}

fn compile_mounted_agent_stores(stores: &[pb::MountedAgentStore]) -> Option<String> {
    let mut lines = Vec::new();
    let mut personal_store: Option<&str> = None;
    for store in stores {
        let path = store.path.trim();
        if path.is_empty() {
            continue;
        }
        let kind = pb::MountedAgentStoreKind::try_from(store.kind)
            .unwrap_or(pb::MountedAgentStoreKind::Unspecified);
        let default_label = match kind {
            pb::MountedAgentStoreKind::Self_ => "Current agent's store",
            pb::MountedAgentStoreKind::Principal => {
                if personal_store.is_none() {
                    personal_store = Some(path);
                }
                "User's personal store"
            }
            pb::MountedAgentStoreKind::Peer => "Peer agent's store",
            pb::MountedAgentStoreKind::Share => "Shared store",
            pb::MountedAgentStoreKind::Unspecified => "Agent store",
        };
        let label = store
            .alias
            .as_deref()
            .map(str::trim)
            .filter(|alias| !alias.is_empty())
            .unwrap_or(default_label);
        let access = if store.read_only { " (read-only)" } else { "" };
        lines.push(format!("- {label}: {path}{access}"));
    }
    if lines.is_empty() {
        return None;
    }
    let mut section = format!("Available persistent agent stores:\n{}", lines.join("\n"));
    section.push_str(
        "\nUse normal file tools with these absolute paths to read or write store contents.",
    );
    if let Some(path) = personal_store {
        section.push_str(&format!(
            " When the user says \"my user store\" or \"my personal store,\" use {path}."
        ));
    }
    section.push_str(" Only use stores listed here; omitted stores are unavailable.");
    Some(section)
}

fn xml(value: &str) -> String {
    value
        .replace('&', "&amp;")
        .replace('"', "&quot;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn protocol_repair_mcp_duplicate_and_collisions() {
        let tool = pb::McpToolDefinition {
            name: "repo.find".into(),
            tool_name: "find".into(),
            provider_identifier: "repo".into(),
            input_schema_json: Some(r#"{"type":"object"}"#.into()),
            ..Default::default()
        };
        let request = pb::AgentRunRequest {
            mcp_tools: Some(pb::McpTools {
                mcp_tools: vec![tool.clone()],
            }),
            ..Default::default()
        };
        let expected = dynamic_mcp(&request, &Default::default()).unwrap();
        let resolve = |t| {
            dynamic_mcp(
                &request,
                &pb::RequestContext {
                    tools: vec![t],
                    ..Default::default()
                },
            )
        };
        assert_eq!(resolve(tool.clone()).unwrap(), expected);
        let mut other = tool.clone();
        other.input_schema_json = None;
        assert_eq!(resolve(other.clone()).unwrap(), expected);
        assert!(dynamic_mcp(
            &Default::default(),
            &pb::RequestContext {
                tools: vec![other],
                ..Default::default()
            }
        )
        .is_err());
        assert!(resolve(pb::McpToolDefinition {
            name: "repo/find".into(),
            ..tool.clone()
        })
        .is_err());
        assert!(resolve(pb::McpToolDefinition {
            provider_identifier: "other".into(),
            ..tool.clone()
        })
        .is_err());
        assert!(resolve(pb::McpToolDefinition {
            input_schema_json: Some(r#"{"type":"object","required":["name"]}"#.into()),
            ..tool
        })
        .is_err());
    }

    fn rule(content: &str) -> pb::CursorRule {
        pb::CursorRule {
            content: content.into(),
            ..Default::default()
        }
    }

    #[test]
    fn merge_local_rules_appends_and_dedupes_by_content() {
        let directory = tempfile::tempdir().unwrap();
        std::fs::write(directory.path().join("a.md"), "shared rule").unwrap();
        std::fs::write(directory.path().join("b.md"), "local only rule").unwrap();
        std::fs::write(directory.path().join("c.md"), "   \n").unwrap();

        let mut context = pb::RequestContext {
            non_file_rules: vec![rule("  shared rule  ")],
            ..Default::default()
        };
        merge_local_rules(&mut context, directory.path());

        let contents = context
            .non_file_rules
            .iter()
            .map(|rule| rule.content.as_str())
            .collect::<Vec<_>>();
        assert_eq!(
            contents,
            ["  shared rule  ", "local only rule"],
            "IDE-sent duplicate is kept once and blank local rules are skipped"
        );
    }

    #[test]
    fn merge_local_rules_survives_a_missing_directory() {
        let directory = tempfile::tempdir().unwrap();
        let mut context = pb::RequestContext::default();
        merge_local_rules(&mut context, &directory.path().join("nested/rules"));
        assert!(context.non_file_rules.is_empty());
    }

    #[test]
    fn compile_context_normalizes_paths_stores_rules_and_skill_guidance() {
        let context = pb::RequestContext {
            env: Some(pb::RequestContextEnv {
                os_version: "win32".into(),
                shell: "powershell".into(),
                workspace_paths: vec![r"e:\repo\".into()],
                terminals_folder: "/tmp/terms".into(),
                mounted_agent_stores: vec![
                    pb::MountedAgentStore {
                        path: "/stores/self/files".into(),
                        kind: pb::MountedAgentStoreKind::Self_ as i32,
                        alias: None,
                        read_only: false,
                    },
                    pb::MountedAgentStore {
                        path: "/stores/user/files".into(),
                        kind: pb::MountedAgentStoreKind::Principal as i32,
                        alias: None,
                        read_only: true,
                    },
                ],
                ..Default::default()
            }),
            git_repos: vec![pb::GitRepoInfo {
                path: "E:/repo".into(),
                status: "clean".into(),
                ..Default::default()
            }],
            rules: vec![pb::CursorRule {
                full_path: "/repo/.cursor/rules/a.mdc".into(),
                content: "Always run tests.".into(),
                ..Default::default()
            }],
            non_file_rules: vec![rule("Be concise.")],
            agent_skills: vec![pb::AgentSkill {
                full_path: "/skills/demo/SKILL.md".into(),
                description: "Demo skill".into(),
                ..Default::default()
            }],
            ..Default::default()
        };
        let compiled = compile_context(&context, "Friday Dec 4, 2026");
        assert!(compiled.contains("Is directory a git repo: Yes, at E:/repo"));
        assert!(compiled.contains("Today's date: Friday Dec 4, 2026"));
        assert!(compiled.contains("Available persistent agent stores:"));
        assert!(compiled.contains("- Current agent's store: /stores/self/files"));
        assert!(compiled.contains("- User's personal store: /stores/user/files (read-only)"));
        assert!(compiled.contains("use /stores/user/files."));
        assert!(compiled.contains("<always_applied_workspace_rules"));
        assert!(compiled.contains("Always run tests."));
        assert!(compiled.contains("<user_rules"));
        assert!(compiled.contains("<user_rule>\nBe concise.\n</user_rule>"));
        assert!(compiled
            .contains("read the skill file at the provided absolute path using the Read tool"));
    }

    #[test]
    fn compile_context_uses_unknown_for_empty_workspace() {
        let context = pb::RequestContext {
            env: Some(pb::RequestContextEnv {
                os_version: "darwin".into(),
                shell: "zsh".into(),
                ..Default::default()
            }),
            ..Default::default()
        };
        let compiled = compile_context(&context, "Friday Dec 4, 2026");
        assert!(compiled.contains("Workspace Path: unknown"));
        assert!(!compiled.contains("Available persistent agent stores:"));
    }

    #[test]
    fn compile_context_deduplicates_rules_and_compacts_large_mcp_catalog() {
        let big_schema = format!(
            "{{\"type\":\"object\",\"description\":\"{}\"}}",
            "x".repeat(2000)
        );
        let tools = (0..25)
            .map(|idx| pb::McpToolDescriptor {
                tool_name: format!("tool_{idx}"),
                definition_path: Some(format!("/mcp/tool_{idx}.json")),
                description: Some(format!("Tool {idx} {}", "desc ".repeat(40))),
                input_schema_json: Some(big_schema.clone()),
                ..Default::default()
            })
            .collect();
        let context = pb::RequestContext {
            rules: vec![
                pb::CursorRule {
                    full_path: "/a.mdc".into(),
                    content: "Keep it simple.".into(),
                    ..Default::default()
                },
                pb::CursorRule {
                    full_path: "/b.mdc".into(),
                    content: "  Keep it simple.  ".into(),
                    ..Default::default()
                },
            ],
            non_file_rules: vec![
                pb::CursorRule {
                    content: "User rule".into(),
                    ..Default::default()
                },
                pb::CursorRule {
                    content: "  User rule  ".into(),
                    ..Default::default()
                },
            ],
            cloud_rule: Some("User rule".into()),
            mcp_meta_tool_options: Some(pb::McpMetaToolOptions {
                mcp_descriptors: vec![pb::McpDescriptor {
                    server_identifier: "big-server".into(),
                    server_name: "Big Server".into(),
                    tools,
                    ..Default::default()
                }],
                ..Default::default()
            }),
            ..Default::default()
        };

        assert!(mcp_catalog_is_compact(&context));
        let compiled = compile_context(&context, "Friday Dec 4, 2026");
        assert_eq!(compiled.matches("Keep it simple.").count(), 1);
        assert_eq!(compiled.matches("User rule").count(), 1);
        assert!(compiled.contains("compact index form"));
        assert!(compiled.contains("call GetMcpTools"));
        assert!(!compiled.contains("<input_schema>"));
        assert!(!compiled.contains("<definition_path>"));
    }
}
