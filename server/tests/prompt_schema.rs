//! Pins the Cursor Prompt and Tool schema surface that providers observe.
//!
//! The snapshot is the contract Stage 3/4 refactors must keep: the same Mode
//! tool selection, the same tool parameter JSON Schemas, and byte-identical
//! Prompt/runtime templates. Regenerate with
//! `cargo run -p crbyok-server --example dump-prompt-schema` after a reviewed
//! Prompt change, never to make a failing test pass.

use std::collections::BTreeSet;

use crbyok_server::cursor::prompting::{Mode, PromptAssets, PromptCompiler};
use crbyok_server::model::{ModelSpec, ToolDefinition};
use serde::{Deserialize, Serialize};

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct PromptSchemaFixture {
    schema_version: u32,
    modes: std::collections::BTreeMap<String, ModeSnapshot>,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct ModeSnapshot {
    tools: Vec<ToolSnapshot>,
    prompt_md: String,
    runtime_md: String,
}

#[derive(Debug, Serialize, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
struct ToolSnapshot {
    name: String,
    description: String,
    parameters: serde_json::Value,
}

fn fixture() -> PromptSchemaFixture {
    let fixture: PromptSchemaFixture = serde_json::from_str(include_str!(
        "../../protocols/cursor/fixtures/prompt_schema.v1.json"
    ))
    .expect("prompt schema fixture must be valid JSON");
    assert_eq!(fixture.schema_version, 1, "unsupported fixture schema");
    fixture
}

fn modes() -> [(&'static str, Mode); 7] {
    [
        ("agent", Mode::Agent),
        ("ask", Mode::Ask),
        ("plan", Mode::Plan),
        ("debug", Mode::Debug),
        ("multitask", Mode::Multitask),
        ("subagent", Mode::Subagent),
        ("compaction", Mode::Compaction),
    ]
}

#[test]
fn every_mode_selects_the_snapshotted_tool_schemas() {
    let fixture = fixture();
    let assets = PromptAssets::embedded().unwrap();
    let mut seen = BTreeSet::new();
    for (name, mode) in modes() {
        assert!(seen.insert(name), "duplicate mode name {name}");
        let snapshot = fixture
            .modes
            .get(name)
            .unwrap_or_else(|| panic!("fixture is missing mode {name}"));
        let actual = assets.mode(mode).tools.clone();
        let expected: Vec<ToolSnapshot> = snapshot
            .tools
            .iter()
            .map(|tool| ToolSnapshot {
                name: tool.name.clone(),
                description: tool.description.clone(),
                parameters: tool.parameters.clone(),
            })
            .collect();
        let actual: Vec<ToolSnapshot> = actual
            .into_iter()
            .map(|tool| ToolSnapshot {
                name: tool.name,
                description: tool.description,
                parameters: tool.parameters,
            })
            .collect();
        assert_eq!(actual, expected, "tool schema drift in mode {name}");
    }
    assert_eq!(seen.len(), fixture.modes.len(), "fixture has unknown modes");
}

#[test]
fn prompt_and_runtime_templates_are_byte_identical() {
    let fixture = fixture();
    let assets = PromptAssets::embedded().unwrap();
    for (name, mode) in modes() {
        let snapshot = &fixture.modes[name];
        assert_eq!(
            assets.mode(mode).prompt,
            snapshot.prompt_md,
            "prompt.md drift in mode {name}"
        );
        assert_eq!(
            assets.mode(mode).runtime,
            snapshot.runtime_md,
            "runtime.md drift in mode {name}"
        );
    }
}

#[test]
fn compiled_tool_selection_matches_the_mode_manifest() {
    let fixture = fixture();
    let assets = PromptAssets::embedded().unwrap();
    let compiler = PromptCompiler::new(assets);
    let mut model = ModelSpec::new("snapshot-model");
    // The manifest lists GenerateImage; only an image-capable model keeps it.
    model.supports_image_generation = true;
    for (name, mode) in modes() {
        let spec = compiler.prompt_spec(mode, &model, &[], false).unwrap();
        let compiled: Vec<&str> = spec.tools.iter().map(|tool| tool.name.as_str()).collect();
        let expected: Vec<&str> = fixture.modes[name]
            .tools
            .iter()
            .map(|tool| tool.name.as_str())
            .collect();
        assert_eq!(
            compiled, expected,
            "compiled tool order drift in mode {name}"
        );
    }
}

#[test]
fn models_without_image_support_lose_only_generate_image() {
    let fixture = fixture();
    let assets = PromptAssets::embedded().unwrap();
    let compiler = PromptCompiler::new(assets);
    let without_images = ModelSpec::new("text-only-model");
    for (name, mode) in modes() {
        let snapshot = &fixture.modes[name];
        let manifest: Vec<&str> = snapshot
            .tools
            .iter()
            .map(|tool| tool.name.as_str())
            .collect();
        if !manifest.contains(&"GenerateImage") {
            continue;
        }
        let spec = compiler
            .prompt_spec(mode, &without_images, &[], false)
            .unwrap();
        let compiled: Vec<&str> = spec.tools.iter().map(|tool| tool.name.as_str()).collect();
        let expected: Vec<&str> = manifest
            .into_iter()
            .filter(|tool_name| *tool_name != "GenerateImage")
            .collect();
        assert_eq!(compiled, expected, "image gating drift in mode {name}");
    }
}

#[test]
fn subagent_progress_tool_is_dropped_only_when_suppressed() {
    let assets = PromptAssets::embedded().unwrap();
    let compiler = PromptCompiler::new(assets);
    let model = ModelSpec::new("snapshot-model");
    let kept = compiler
        .prompt_spec(Mode::Subagent, &model, &[], false)
        .unwrap();
    let suppressed = compiler
        .prompt_spec(Mode::Subagent, &model, &[], true)
        .unwrap();
    assert!(kept
        .tools
        .iter()
        .any(|tool| tool.name == "UpdateCurrentStep"));
    assert!(!suppressed
        .tools
        .iter()
        .any(|tool| tool.name == "UpdateCurrentStep"));
    assert_eq!(kept.tools.len(), suppressed.tools.len() + 1);
}

#[test]
fn dynamic_tools_append_after_the_mode_tools_in_name_order() {
    let assets = PromptAssets::embedded().unwrap();
    let compiler = PromptCompiler::new(assets);
    let model = ModelSpec::new("snapshot-model");
    let dynamic = vec![
        ToolDefinition {
            name: "mcp_zeta".into(),
            description: "zeta".into(),
            parameters: serde_json::json!({"type": "object"}),
        },
        ToolDefinition {
            name: "mcp_alpha".into(),
            description: "alpha".into(),
            parameters: serde_json::json!({"type": "object"}),
        },
    ];
    let without = compiler
        .prompt_spec(Mode::Agent, &model, &[], false)
        .unwrap();
    let spec = compiler
        .prompt_spec(Mode::Agent, &model, &dynamic, false)
        .unwrap();
    assert_eq!(spec.tools.len(), without.tools.len() + 2);
    let names: Vec<&str> = spec.tools.iter().map(|tool| tool.name.as_str()).collect();
    assert_eq!(&names[..without.tools.len()], names_without(&without.tools));
    assert_eq!(&names[without.tools.len()..], ["mcp_alpha", "mcp_zeta"]);
}

fn names_without(tools: &[ToolDefinition]) -> Vec<&str> {
    tools.iter().map(|tool| tool.name.as_str()).collect()
}

#[test]
fn dynamic_tools_cannot_shadow_a_mode_tool() {
    let assets = PromptAssets::embedded().unwrap();
    let compiler = PromptCompiler::new(assets);
    let model = ModelSpec::new("snapshot-model");
    let conflict = vec![ToolDefinition {
        name: "Read".into(),
        description: "shadowed".into(),
        parameters: serde_json::json!({"type": "object"}),
    }];
    let error = compiler
        .prompt_spec(Mode::Agent, &model, &conflict, false)
        .unwrap_err();
    assert!(
        error.to_string().contains("conflicts with a mode tool"),
        "unexpected error: {error}"
    );
}
