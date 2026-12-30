//! Verifies stable checkpoint Message encoding and recovery behavior.
use std::collections::HashSet;

use serde_json::{json, Value};

use crate::model::{
    project_messages, CanonicalMessage, ContentPart, MessageContent, ProjectedContent,
    ProjectedMessage, ProviderReplayState, Role, ToolCall, ToolResultContent, ToolRoundAssistant,
};

use super::{
    decode, decode_pending,
    encode::{encode_projected, wire_message},
    staged_tool_round,
};

#[test]
fn pending_tool_round_is_one_complete_assistant_message_and_round_trips() {
    let replay_state = ProviderReplayState {
        provider_kind: "anthropic".into(),
        value: json!({"blocks":[{"type":"thinking","thinking":"why","signature":"sig"}]}),
    };
    let assistant = ToolRoundAssistant {
        text: "before tools".into(),
        thinking: "why".into(),
        model_call_id: "model-call".into(),
        replay_state: Some(replay_state.clone()),
    };
    let calls = vec![
        ToolCall {
            index: 0,
            call_id: "a".into(),
            model_call_id: "model-call".into(),
            name: "Read".into(),
            arguments_text: r#"{"path":"/a"}"#.into(),
            arguments: json!({"path":"/a"}),
            argument_error: Some("Read arguments are not valid JSON".into()),
        },
        ToolCall {
            index: 1,
            call_id: "b".into(),
            model_call_id: "model-call".into(),
            name: "Grep".into(),
            arguments_text: r#"{"pattern":"x"}"#.into(),
            arguments: json!({"pattern":"x"}),
            argument_error: None,
        },
    ];
    let pending = staged_tool_round(
        &assistant,
        &calls,
        "claude",
        &["Read".into(), "Grep".into()],
        &HashSet::new(),
        42,
    )
    .unwrap();
    let wire: Value = serde_json::from_str(&pending).unwrap();
    assert_eq!(wire["id"], "1");
    assert_eq!(
        wire["providerOptions"]["cursor"]["pendingToolExecutionContracts"]["a"]["toolIdentifier"],
        "READ"
    );
    assert_eq!(
        wire["providerOptions"]["cursor"]["pendingToolExecutionContracts"]["a"]["argumentError"],
        "Read arguments are not valid JSON"
    );
    assert_eq!(wire["role"], "assistant");
    assert_eq!(
        wire["providerOptions"]["cursor"]["pendingToolExecutionContracts"]
            .as_object()
            .unwrap()
            .len(),
        2
    );
    assert_eq!(
        wire["content"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|part| part["type"] == "tool-call")
            .count(),
        2
    );

    let recovered = decode_pending(&pending).unwrap();
    assert_eq!(recovered.assistant.replay_state, Some(replay_state));
    assert_eq!(recovered.calls.len(), 2);
    assert_eq!(recovered.calls[0].call_id, "a");
    assert_eq!(
        recovered.calls[0].argument_error.as_deref(),
        Some("Read arguments are not valid JSON")
    );
    assert_eq!(recovered.calls[1].call_id, "b");
}

#[test]
fn cursor_wire_ids_are_projection_metadata_not_internal_message_ids() {
    let assistant = ProjectedMessage {
        message_id: "internal-assistant-id".into(),
        role: Role::Assistant,
        content: ProjectedContent::Assistant {
            text: "done".into(),
            thinking: String::new(),
            replay_state: None,
            calls: Vec::new(),
        },
    };
    let result = ProjectedMessage {
        message_id: "internal-result-id".into(),
        role: Role::Tool,
        content: ProjectedContent::ToolResult(ToolResultContent {
            call_id: "call-1".into(),
            name: "Read".into(),
            content: "ok".into(),
            is_error: false,
            image: None,
            provider_parts: Vec::new(),
        }),
    };

    assert_eq!(
        serde_json::to_value(wire_message(&assistant, "model", None).unwrap()).unwrap()["id"],
        "1"
    );
    assert_eq!(
        serde_json::to_value(wire_message(&result, "model", None).unwrap()).unwrap()["id"],
        "call-1"
    );
}

#[test]
fn runtime_wire_identity_survives_checkpoint_hydration() {
    let wire = json!({
        "role": "user",
        "id": "runtime:subagent-completed:child-id",
        "content": "child completed",
    });
    let message = decode(
        serde_json::to_vec(&wire).unwrap().as_slice(),
        "cursor-root:blob-id:19".into(),
    )
    .unwrap();

    assert_eq!(message.message_id, "runtime:subagent-completed:child-id");
    assert_eq!(
        message.runtime_event_id.as_deref(),
        Some("subagent-completed:child-id")
    );
}

#[test]
fn request_context_identity_survives_checkpoint_hydration() {
    let wire = json!({
        "role": "user",
        "id": "request-context:digest",
        "content": "<rules>current rules</rules>",
    });
    let message = decode(
        serde_json::to_vec(&wire).unwrap().as_slice(),
        "cursor-root:blob-id:20".into(),
    )
    .unwrap();

    assert_eq!(message.message_id, "request-context:digest");
    assert_eq!(message.origin, crate::model::Origin::Prompt);
}

#[test]
fn cursor_user_image_uses_image_field() {
    let wire = json!({
        "role": "user",
        "id": "user-image",
        "content": [
            {"type":"text", "text":"look"},
            {"type":"image", "image":"AQID", "mimeType":"image/png"},
        ],
    });
    let message = decode(
        serde_json::to_vec(&wire).unwrap().as_slice(),
        "cursor-root:user-image".into(),
    )
    .unwrap();
    assert!(matches!(
        &message.content,
        MessageContent::Parts { parts }
            if parts[1] == ContentPart::Image {
                mime_type: "image/png".into(),
                data: vec![1, 2, 3],
            }
    ));

    let projected = project_messages(&[message]).unwrap();
    let encoded =
        serde_json::to_value(wire_message(&projected[0], "model", None).unwrap()).unwrap();
    assert_eq!(encoded["content"][1]["image"], "AQID");
    assert!(encoded["content"][1].get("data").is_none());
}

#[test]
fn repeated_cursor_wire_ids_do_not_merge_distinct_tool_rounds() {
    fn assistant(call_id: &str, internal_id: &str) -> CanonicalMessage {
        let wire = json!({
            "role": "assistant",
            "id": "1",
            "content": [{
                "type": "tool-call",
                "toolCallId": call_id,
                "toolName": "Read",
                "args": {"path": format!("/{call_id}")},
            }],
        });
        decode(
            serde_json::to_vec(&wire).unwrap().as_slice(),
            internal_id.into(),
        )
        .unwrap()
    }
    fn result(call_id: &str, internal_id: &str) -> CanonicalMessage {
        let wire = json!({
            "role": "tool",
            "id": call_id,
            "content": [{
                "type": "tool-result",
                "toolCallId": call_id,
                "toolName": "Read",
                "result": "ok",
            }],
        });
        decode(
            serde_json::to_vec(&wire).unwrap().as_slice(),
            internal_id.into(),
        )
        .unwrap()
    }

    let messages = vec![
        assistant("a", "cursor-root:a"),
        result("a", "cursor-root:a-result"),
        assistant("b", "cursor-root:b"),
        result("b", "cursor-root:b-result"),
    ];
    assert_ne!(messages[0].message_id, messages[2].message_id);
    let projected = project_messages(&messages).unwrap();
    assert_eq!(projected.len(), 4);
    assert!(matches!(
        &projected[0].content,
        ProjectedContent::Assistant { calls, .. } if calls[0].call_id == "a"
    ));
    assert!(matches!(
        &projected[2].content,
        ProjectedContent::Assistant { calls, .. } if calls[0].call_id == "b"
    ));
}

#[test]
fn opaque_cursor_reasoning_signature_round_trips_without_decoding() {
    let signature = "opaque-url-safe_signature-value";
    let wire = json!({
        "role": "assistant",
        "id": "1",
        "content": [{"type":"reasoning", "text":"", "signature":signature}],
    });
    let message = decode(
        serde_json::to_vec(&wire).unwrap().as_slice(),
        "cursor-root:opaque".into(),
    )
    .unwrap();
    let MessageContent::Assistant { replay_state, .. } = &message.content else {
        panic!("expected assistant");
    };
    assert_eq!(
        replay_state.as_ref().unwrap().provider_kind,
        "cursor_opaque"
    );
    let projected = project_messages(&[message]).unwrap();
    let encoded =
        serde_json::to_value(wire_message(&projected[0], "model", None).unwrap()).unwrap();
    assert_eq!(encoded["content"][0]["signature"], signature);
}

#[test]
fn wire_messages_serialize_role_as_first_json_key() {
    let messages = vec![
        CanonicalMessage::text(
            "runtime:turn-1",
            Role::User,
            crate::model::Origin::Runtime,
            "<user_query>\nhello\n</user_query>",
        ),
        CanonicalMessage {
            message_id: "assistant-1".into(),
            role: Role::Assistant,
            origin: crate::model::Origin::Assistant,
            content: MessageContent::Assistant {
                text: String::new(),
                thinking: String::new(),
                tool_round_id: Some(crate::model::ToolRoundId::new("round-1")),
                replay_state: None,
                tool_calls: vec![crate::model::ToolCallContent {
                    index: 0,
                    call_id: "call-1".into(),
                    name: "Read".into(),
                    arguments: json!({"path": "/tmp/a"}),
                }],
            },
            runtime_event_id: None,
        },
        CanonicalMessage {
            message_id: "tool-1".into(),
            role: Role::Tool,
            origin: crate::model::Origin::Tool,
            content: MessageContent::ToolResult(ToolResultContent {
                call_id: "call-1".into(),
                name: "Read".into(),
                content: "ok".into(),
                is_error: false,
                image: None,
                provider_parts: Vec::new(),
            }),
            runtime_event_id: None,
        },
    ];
    let encoded = encode_projected(
        "system instructions",
        project_messages(&messages).unwrap(),
        "test-model",
    )
    .unwrap();
    assert_eq!(encoded.len(), 4);
    let roots: Vec<serde_json::Value> = encoded
        .iter()
        .map(|v| serde_json::from_slice(v).unwrap())
        .collect();
    assert_eq!(roots[0]["content"], "system instructions");
    assert!(roots[1..].iter().all(|v| v["content"].is_array()));
    assert!(
        encoded[0].starts_with(br#"{"role":"system""#),
        "system message must start with role: {}",
        String::from_utf8_lossy(&encoded[0])
    );
    assert!(
        encoded[1].starts_with(br#"{"role":"user""#),
        "user message must start with role: {}",
        String::from_utf8_lossy(&encoded[1])
    );
    assert!(
        encoded[2].starts_with(br#"{"role":"assistant""#),
        "assistant message must start with role: {}",
        String::from_utf8_lossy(&encoded[2])
    );
    assert!(
        encoded[3].starts_with(br#"{"role":"tool""#),
        "tool message must start with role: {}",
        String::from_utf8_lossy(&encoded[3])
    );

    let decoded_user = decode(&encoded[1], "cursor-root:1".into()).unwrap();
    assert_eq!(decoded_user.role, Role::User);
    assert_eq!(decoded_user.message_id, "runtime:turn-1");
    let decoded_tool = decode(&encoded[3], "cursor-root:3".into()).unwrap();
    assert_eq!(decoded_tool.role, Role::Tool);
}

#[test]
fn protocol_repair_multiple_signatures_recover_pending_tools() {
    use base64::{engine::general_purpose::STANDARD, Engine};
    let state = ProviderReplayState {
        provider_kind: "gemini".into(),
        value: json!({"data":1}),
    };
    let envelope = format!(
        "{}{}",
        super::REPLAY_ENVELOPE_PREFIX,
        STANDARD.encode(serde_json::to_vec(&state).unwrap())
    );
    let pending = |a: &str, b: &str| {
        decode_pending(&json!({
        "role":"assistant","providerOptions":{"cursor":{"pendingToolCallStartedAtMs":10}},
        "content":[{"type":"reasoning","signature":a,"text":"one"},{"type":"reasoning","signature":b,"text":"two"},
        {"type":"text","text":"answer"},{"type":"tool-call","toolCallId":"x","toolName":"Read","args":{"path":"a"}}]
    }).to_string())
    };
    let result = pending("first", "second").unwrap();
    assert_eq!(result.assistant.thinking, "onetwo");
    assert_eq!(result.assistant.text, "answer");
    assert_eq!(result.assistant.replay_state.unwrap().value, "first");
    assert_eq!(result.calls[0].call_id, "x");
    assert_eq!(result.calls[0].arguments["path"], "a");
    for (a, b) in [("opaque", envelope.as_str()), (envelope.as_str(), "opaque")] {
        assert_eq!(
            pending(a, b).unwrap().assistant.replay_state,
            Some(state.clone())
        );
    }
    assert!(pending(&envelope, &envelope).is_err());
    assert!(pending("opaque", "crbyok:v1:!").is_err());
}

#[test]
fn protocol_repair_history_image_formats_and_errors() {
    let read = |part: Value| {
        decode(
            json!({"role":"user","content":[{"type":"text","text":"first"},part]})
                .to_string()
                .as_bytes(),
            "user".into(),
        )
    };
    for part in [
        json!({"type":"image","image":{"__type":"Uint8Array","hex":"010203"},"mimeType":"image/png"}),
        json!({"type":"image","image":"data:image/png;base64,AQID"}),
        json!({"type":"image","data":"AQID","mediaType":"image/png"}),
    ] {
        assert_eq!(
            read(part).unwrap().content,
            MessageContent::Parts {
                parts: vec![
                    ContentPart::Text {
                        text: "first".into()
                    },
                    ContentPart::Image {
                        data: vec![1, 2, 3],
                        mime_type: "image/png".into()
                    }
                ]
            }
        );
    }
    for input in [
        "",
        "data:image/jpeg;base64,AQID",
        "https://private.invalid/a",
        "secret!",
    ] {
        let e = read(json!({"type":"image","image":input,"mimeType":"image/png"}))
            .unwrap_err()
            .to_string();
        assert!(
            e.contains("part 2") && !e.contains("private") && !e.contains("secret"),
            "{e}"
        );
    }
}
