//! Core logic for local BYOK Cursor Agent Review (BugBot).
//!
//! Filters noisy generated/lock files, slices git diffs to fit the selected
//! review budget and model context window, formats read-only client tool
//! results (`read` / `grep` / `ls`), and parses structured JSON defect reports.
use std::fmt::Write as _;

use serde::Deserialize;

use crate::{
    cursor::protocol::proto::{agent::v1 as agent, aiserver::v1 as ai},
    storage::AgentReviewBudget,
};

fn estimate_text_tokens(text: &str) -> usize {
    if text.is_empty() {
        return 0;
    }
    let mut cjk = 0usize;
    let mut other = 0usize;
    for ch in text.chars() {
        if ('\u{4E00}'..='\u{9FFF}').contains(&ch)
            || ('\u{3400}'..='\u{4DBF}').contains(&ch)
            || ('\u{3040}'..='\u{30FF}').contains(&ch)
            || ('\u{AC00}'..='\u{D7AF}').contains(&ch)
        {
            cjk += 1;
        } else {
            other += 1;
        }
    }
    cjk + other.div_ceil(4)
}

pub const DEFAULT_REVIEW_ROUNDS: usize = 5;
pub const MAX_REVIEW_ROUNDS: usize = 10;
pub const REVIEW_OUTPUT_TOKENS: u64 = 16_000;
pub const TOOL_RESULT_RESERVE_TOKENS: u64 = 16_000;
pub const MAX_TOOL_RESULT_CHARS: usize = 24_000;
pub const TOTAL_TOOL_RESULT_CHARS: usize = 48_000;
pub const MAX_MODEL_OUTPUT_CHARS: usize = 256 * 1024;

const SKIPPED_FILE_NAMES: &[&str] = &[
    "package-lock.json",
    "npm-shrinkwrap.json",
    "pnpm-lock.yaml",
    "yarn.lock",
    "bun.lockb",
    "cargo.lock",
    "go.sum",
    "poetry.lock",
    "composer.lock",
    "gemfile.lock",
];

const SKIPPED_FILE_SUFFIXES: &[&str] = &[
    ".min.js",
    ".min.css",
    ".map",
    ".snap",
    ".pb.go",
    ".lock",
    ".generated.ts",
    ".generated.rs",
];

const SKIPPED_DIRS: &[&str] = &[
    "/dist/",
    "/build/",
    "/vendor/",
    "/node_modules/",
    "/target/",
    "/coverage/",
    "/__snapshots__/",
    "/.next/",
];

#[derive(Debug, Clone, PartialEq)]
pub enum ReviewTurnAction {
    Tool(ReviewToolRequest),
    Final(ReviewFinalOutput),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReviewToolRequest {
    pub tool: String,
    pub path: Option<String>,
    pub pattern: Option<String>,
    pub glob: Option<String>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct ReviewFinalOutput {
    pub summary: String,
    pub issues: Vec<ReviewIssue>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct ReviewIssue {
    pub title: String,
    pub description: String,
    pub severity: String,
    pub category: String,
    pub confidence: f32,
    pub file: String,
    pub start_line: i32,
    pub end_line: i32,
}

#[derive(Debug, Deserialize)]
struct RawReviewReply {
    #[serde(default)]
    action: String,
    #[serde(default)]
    tool: Option<String>,
    #[serde(default)]
    path: Option<String>,
    #[serde(default)]
    pattern: Option<String>,
    #[serde(default)]
    glob: Option<String>,
    #[serde(default)]
    summary: Option<String>,
    #[serde(default)]
    issues: Vec<RawReviewIssue>,
}

#[derive(Debug, Deserialize)]
struct RawReviewIssue {
    #[serde(default)]
    title: String,
    #[serde(default)]
    description: String,
    #[serde(default)]
    severity: String,
    #[serde(default)]
    category: String,
    #[serde(default)]
    confidence: Option<f32>,
    #[serde(default)]
    file: String,
    #[serde(default)]
    start_line: i32,
    #[serde(default)]
    end_line: i32,
}

pub fn effective_input_budget_tokens(
    budget: AgentReviewBudget,
    model_window_tokens: Option<u64>,
) -> usize {
    let preset = budget.max_input_tokens();
    let window_cap = model_window_tokens
        .map(|window| window.saturating_sub(REVIEW_OUTPUT_TOKENS + TOOL_RESULT_RESERVE_TOKENS))
        .unwrap_or(preset);
    preset.min(window_cap).max(8_000) as usize
}

pub fn should_skip_file(path: &str, is_generated: Option<bool>) -> bool {
    if is_generated == Some(true) {
        return true;
    }
    let normalized = path.replace('\\', "/").to_ascii_lowercase();
    let file_name = normalized.rsplit('/').next().unwrap_or(normalized.as_str());
    if SKIPPED_FILE_NAMES.contains(&file_name) {
        return true;
    }
    if SKIPPED_FILE_SUFFIXES
        .iter()
        .any(|suffix| normalized.ends_with(suffix))
    {
        return true;
    }
    let wrapped = format!("/{normalized}");
    SKIPPED_DIRS.iter().any(|dir| wrapped.contains(dir))
}

pub fn build_review_prompt_input(request: &ai::StreamBugBotRequest, max_tokens: usize) -> String {
    let mut output = String::new();
    if let Some(instructions) = request
        .user_instructions
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        let _ = writeln!(
            output,
            "<user_instructions>\n{instructions}\n</user_instructions>\n"
        );
    }
    if let Some(guidelines) = request
        .bug_detection_guidelines
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        let _ = writeln!(output, "<guidelines>\n{guidelines}\n</guidelines>\n");
    }
    if let Some(file) = request
        .constrain_to_file
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        let _ = write!(output, "Focus on file: {file}");
        if let Some(range) = request.constrain_to_range {
            let _ = write!(
                output,
                " (lines {}-{})",
                range.start_line, range.end_line_inclusive
            );
        }
        output.push_str("\n\n");
    }

    let mut used_tokens = estimate_text_tokens(&output);
    let mut skipped_files = Vec::new();
    let mut truncated_files = Vec::new();

    if let Some(git_diff) = request.git_diff.as_ref() {
        output.push_str("<git_diff>\n");
        for file in &git_diff.diffs {
            let display_path = if !file.to.trim().is_empty() {
                file.to.trim()
            } else {
                file.from.trim()
            };
            if should_skip_file(display_path, file.is_generated) {
                skipped_files.push(display_path.to_owned());
                continue;
            }
            let header = format!(
                "=== {} (+{} / -{}) ===\n",
                display_path, file.added, file.removed
            );
            let header_tokens = estimate_text_tokens(&header);
            if used_tokens + header_tokens > max_tokens {
                truncated_files.push(display_path.to_owned());
                continue;
            }
            output.push_str(&header);
            used_tokens += header_tokens;

            let mut file_truncated = false;
            for chunk in &file.chunks {
                let hunk = render_hunk(chunk);
                let hunk_tokens = estimate_text_tokens(&hunk);
                if used_tokens + hunk_tokens > max_tokens {
                    file_truncated = true;
                    break;
                }
                output.push_str(&hunk);
                used_tokens += hunk_tokens;
            }
            if file_truncated {
                output.push_str(
                    "... [remaining hunks truncated due to budget; use read tool if needed]\n",
                );
                truncated_files.push(display_path.to_owned());
            }
            output.push('\n');
        }
        output.push_str("</git_diff>\n");
    }

    if !request.context_files.is_empty() && used_tokens < max_tokens {
        output.push_str("\n<context_files>\n");
        for block in &request.context_files {
            let path = block.relative_workspace_path.trim();
            if should_skip_file(path, None) {
                continue;
            }
            let content = block
                .file_contents
                .as_deref()
                .filter(|s| !s.is_empty())
                .unwrap_or(block.contents.as_str());
            let section = format!("--- {path} ---\n{content}\n");
            let tokens = estimate_text_tokens(&section);
            if used_tokens + tokens > max_tokens {
                truncated_files.push(path.to_owned());
                continue;
            }
            output.push_str(&section);
            used_tokens += tokens;
        }
        output.push_str("</context_files>\n");
    }

    if !skipped_files.is_empty() {
        let _ = writeln!(
            output,
            "\nSkipped generated/lock files: {}",
            skipped_files.join(", ")
        );
    }
    if !truncated_files.is_empty() {
        let _ = writeln!(
            output,
            "Truncated due to token budget (inspect via read/grep if needed): {}",
            truncated_files.join(", ")
        );
    }

    output
}

fn render_hunk(chunk: &ai::file_diff::Chunk) -> String {
    let mut text = format!(
        "@@ -{},{} +{},{} @@\n",
        chunk.old_start, chunk.old_lines, chunk.new_start, chunk.new_lines
    );
    if !chunk.lines.is_empty() {
        for line in &chunk.lines {
            text.push_str(line);
            if !line.ends_with('\n') {
                text.push('\n');
            }
        }
    } else if !chunk.content.is_empty() {
        text.push_str(&chunk.content);
        if !chunk.content.ends_with('\n') {
            text.push('\n');
        }
    }
    text
}

pub fn parse_review_reply(raw: &str) -> Result<ReviewTurnAction, String> {
    let candidate = extract_json_object(raw)
        .ok_or_else(|| "no JSON object found in review output".to_owned())?;
    let parsed: RawReviewReply =
        serde_json::from_str(candidate).map_err(|err| format!("invalid review JSON: {err}"))?;
    match parsed.action.trim().to_ascii_lowercase().as_str() {
        "tool" => {
            let tool = parsed.tool.unwrap_or_default().trim().to_ascii_lowercase();
            if !matches!(tool.as_str(), "read" | "grep" | "ls") {
                return Err(format!("unsupported review tool: {tool}"));
            }
            Ok(ReviewTurnAction::Tool(ReviewToolRequest {
                tool,
                path: parsed
                    .path
                    .map(|s| s.trim().to_owned())
                    .filter(|s| !s.is_empty()),
                pattern: parsed
                    .pattern
                    .map(|s| s.trim().to_owned())
                    .filter(|s| !s.is_empty()),
                glob: parsed
                    .glob
                    .map(|s| s.trim().to_owned())
                    .filter(|s| !s.is_empty()),
            }))
        }
        "final" | "" => {
            let summary = parsed.summary.unwrap_or_default().trim().to_owned();
            let issues = parsed
                .issues
                .into_iter()
                .filter(|issue| {
                    !issue.description.trim().is_empty() || !issue.title.trim().is_empty()
                })
                .map(|issue| {
                    let start_line = issue.start_line.max(1);
                    let end_line = issue.end_line.max(start_line);
                    let severity = match issue.severity.trim().to_ascii_lowercase().as_str() {
                        "high" | "critical" => "high",
                        "low" => "low",
                        _ => "medium",
                    }
                    .to_owned();
                    let category = if issue.category.trim().is_empty() {
                        "correctness".to_owned()
                    } else {
                        issue.category.trim().to_ascii_lowercase()
                    };
                    ReviewIssue {
                        title: issue.title.trim().to_owned(),
                        description: issue.description.trim().to_owned(),
                        severity,
                        category,
                        confidence: issue.confidence.unwrap_or(0.8).clamp(0.0, 1.0),
                        file: issue.file.trim().to_owned(),
                        start_line,
                        end_line,
                    }
                })
                .collect();
            Ok(ReviewTurnAction::Final(ReviewFinalOutput {
                summary,
                issues,
            }))
        }
        other => Err(format!("unknown review action: {other}")),
    }
}

pub fn extract_json_object(raw: &str) -> Option<&str> {
    let trimmed = raw.trim();
    if trimmed.starts_with('{') && trimmed.ends_with('}') {
        return Some(trimmed);
    }
    let start = trimmed.find('{')?;
    let end = trimmed.rfind('}')?;
    (end >= start).then_some(&trimmed[start..=end])
}

pub fn build_exec_server_message(
    id: u32,
    exec_id: &str,
    request: &ReviewToolRequest,
) -> Option<agent::ExecServerMessage> {
    let message = match request.tool.as_str() {
        "read" => {
            let path = request.path.clone()?;
            agent::exec_server_message::Message::ReadArgs(agent::ReadArgs {
                path,
                tool_call_id: exec_id.to_owned(),
                offset: None,
                limit: Some(400),
                encoding_hint: None,
            })
        }
        "grep" => {
            let pattern = request.pattern.clone()?;
            agent::exec_server_message::Message::GrepArgs(agent::GrepArgs {
                pattern,
                path: request.path.clone(),
                glob: request.glob.clone(),
                output_mode: Some("content".into()),
                head_limit: Some(80),
                tool_call_id: exec_id.to_owned(),
                ..Default::default()
            })
        }
        "ls" => agent::exec_server_message::Message::LsArgs(agent::LsArgs {
            path: request.path.clone().unwrap_or_else(|| ".".into()),
            tool_call_id: exec_id.to_owned(),
            ..Default::default()
        }),
        _ => return None,
    };
    Some(agent::ExecServerMessage {
        id,
        exec_id: exec_id.to_owned(),
        message: Some(message),
        ..Default::default()
    })
}

pub fn format_exec_client_message(msg: &agent::ExecClientMessage) -> String {
    let raw = match msg.message.as_ref() {
        Some(agent::exec_client_message::Message::ReadResult(res)) => match res.result.as_ref() {
            Some(agent::read_result::Result::Success(ok)) => match ok.output.as_ref() {
                Some(agent::read_success::Output::Content(text)) => text.clone(),
                Some(agent::read_success::Output::Data(bytes)) => {
                    format!("[binary file: {} bytes]", bytes.len())
                }
                None => String::new(),
            },
            Some(other) => format!("read failed: {other:?}"),
            None => "read returned empty result".into(),
        },
        Some(agent::exec_client_message::Message::GrepResult(res)) => format!("{res:?}"),
        Some(agent::exec_client_message::Message::LsResult(res)) => format!("{res:?}"),
        Some(other) => format!("{other:?}"),
        None => "empty exec result".into(),
    };
    truncate_chars(&raw, MAX_TOOL_RESULT_CHARS)
}

pub fn truncate_chars(text: &str, max_chars: usize) -> String {
    if text.chars().count() <= max_chars {
        return text.to_owned();
    }
    let truncated: String = text.chars().take(max_chars).collect();
    format!("{truncated}\n...[truncated]")
}

pub fn status_response(
    status: ai::bug_bot_status::Status,
    message: impl Into<String>,
    iterations_completed: Option<i32>,
    total_iterations: Option<i32>,
) -> ai::StreamBugBotAgenticServerMessage {
    ai::StreamBugBotAgenticServerMessage {
        message: Some(
            ai::stream_bug_bot_agentic_server_message::Message::BugbotResponse(
                ai::StreamBugBotResponse {
                    bug_reports: None,
                    status: Some(ai::BugBotStatus {
                        status: status as i32,
                        message: message.into(),
                        iterations_completed,
                        total_iterations,
                        ..Default::default()
                    }),
                    summary: None,
                    trial_notification: None,
                    num_turns: iterations_completed,
                },
            ),
        ),
    }
}

pub fn final_response(
    output: ReviewFinalOutput,
    turns: i32,
) -> ai::StreamBugBotAgenticServerMessage {
    let reports: Vec<ai::BugReport> = output
        .issues
        .into_iter()
        .enumerate()
        .map(|(index, issue)| ai::BugReport {
            locations: vec![ai::BugLocation {
                file: issue.file,
                start_line: issue.start_line,
                end_line: issue.end_line,
                code_lines: Vec::new(),
            }],
            id: format!("crbyok-review-{}", index + 1),
            description: issue.description,
            confidence: Some(issue.confidence),
            category: Some(issue.category),
            severity: Some(issue.severity),
            title: (!issue.title.is_empty()).then_some(issue.title),
            rationale: None,
            triggered_by_rule_id: None,
            model_confidence: Some(issue.confidence),
        })
        .collect();
    ai::StreamBugBotAgenticServerMessage {
        message: Some(
            ai::stream_bug_bot_agentic_server_message::Message::BugbotResponse(
                ai::StreamBugBotResponse {
                    bug_reports: Some(ai::BugReports {
                        bug_reports: reports,
                    }),
                    status: Some(ai::BugBotStatus {
                        status: ai::bug_bot_status::Status::Done as i32,
                        message: "Review complete".into(),
                        iterations_completed: Some(turns),
                        total_iterations: Some(turns),
                        ..Default::default()
                    }),
                    summary: (!output.summary.is_empty()).then_some(output.summary),
                    trial_notification: None,
                    num_turns: Some(turns),
                },
            ),
        ),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn skips_lockfiles_generated_and_build_dirs() {
        assert!(should_skip_file("Cargo.lock", None));
        assert!(should_skip_file("apps/desktop/package-lock.json", None));
        assert!(should_skip_file("web/dist/app.js", None));
        assert!(should_skip_file("foo/bar.generated.ts", None));
        assert!(should_skip_file("src/main.rs", Some(true)));
        assert!(!should_skip_file("server/src/main.rs", Some(false)));
    }

    #[test]
    fn builds_budgeted_diff_and_marks_truncated_and_skipped_files() {
        let req = ai::StreamBugBotRequest {
            git_diff: Some(ai::GitDiff {
                diffs: vec![
                    ai::FileDiff {
                        to: "Cargo.lock".into(),
                        added: 100,
                        removed: 50,
                        ..Default::default()
                    },
                    ai::FileDiff {
                        to: "src/lib.rs".into(),
                        added: 10,
                        removed: 2,
                        chunks: vec![ai::file_diff::Chunk {
                            old_start: 1,
                            old_lines: 2,
                            new_start: 1,
                            new_lines: 3,
                            lines: vec!["+let x = 1;".into()],
                            ..Default::default()
                        }],
                        ..Default::default()
                    },
                ],
                ..Default::default()
            }),
            ..Default::default()
        };

        let text = build_review_prompt_input(&req, 4_000);
        assert!(text.contains("src/lib.rs"));
        assert!(text.contains("+let x = 1;"));
        assert!(text.contains("Skipped generated/lock files: Cargo.lock"));
    }

    #[test]
    fn parses_tool_and_final_json_even_with_markdown_fences() {
        let tool_reply =
            "```json\n{\"action\":\"tool\",\"tool\":\"read\",\"path\":\"src/lib.rs\"}\n```";
        assert_eq!(
            parse_review_reply(tool_reply).unwrap(),
            ReviewTurnAction::Tool(ReviewToolRequest {
                tool: "read".into(),
                path: Some("src/lib.rs".into()),
                pattern: None,
                glob: None,
            })
        );

        let final_reply = r#"{"action":"final","summary":"Found 1 bug","issues":[{"title":"Nil deref","description":"Unchecked unwrap","severity":"high","category":"correctness","confidence":0.95,"file":"src/lib.rs","start_line":10,"end_line":12}]}"#;
        let ReviewTurnAction::Final(out) = parse_review_reply(final_reply).unwrap() else {
            panic!("expected final");
        };
        assert_eq!(out.summary, "Found 1 bug");
        assert_eq!(out.issues.len(), 1);
        assert_eq!(out.issues[0].file, "src/lib.rs");
        assert_eq!(out.issues[0].severity, "high");
    }
}
