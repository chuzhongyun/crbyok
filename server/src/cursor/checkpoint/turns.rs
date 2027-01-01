//! Projects buffered steps into Cursor Conversation turns.
use prost::Message;

use crate::{
    cursor::{checkpoint::PendingSteps, protocol::proto::agent::v1 as pb},
    storage::BlobId,
    Error, Result,
};

use super::CheckpointBuilder;

#[derive(Clone)]
pub(super) struct TurnFrontier {
    pub(super) preceding: Vec<BlobId>,
    pub(super) current_id: Option<BlobId>,
    pub(super) ephemeral_turn_id: Option<BlobId>,
    pub(super) current: pb::AgentConversationTurnStructure,
}

impl CheckpointBuilder {
    pub(super) async fn project_turns(
        &mut self,
        mode: i32,
        presentation: &PendingSteps,
    ) -> Result<Vec<BlobId>> {
        self.ensure_turn(mode).await?;
        // Keep byte-exact snapshots outside the bounded, model-visible tool diff.
        // Across repeated writes only the current content changes.
        for (path, edit) in &presentation.file_edits {
            let initial_content = match self.base.file_states_v2.get(path) {
                Some(state) => state.initial_content.clone(),
                None => match &edit.before {
                    Some(before) => {
                        Some(self.sync.push(before.as_bytes()).await?.as_bytes().to_vec())
                    }
                    None => None,
                },
            };
            let content = self.sync.push(edit.after.as_bytes()).await?;
            self.base.file_states_v2.insert(
                path.clone(),
                pb::FileStateStructure {
                    initial_content,
                    content: Some(content.as_bytes().to_vec()),
                },
            );
        }
        let Some(turn) = self.turn.as_mut() else {
            return self
                .base
                .turns
                .iter()
                .map(|id| BlobId::from_bytes(id))
                .collect();
        };
        let changed = !presentation.steps.is_empty();
        for step in &presentation.steps {
            let mut encoded = Vec::new();
            step.encode(&mut encoded)?;
            let id = self.sync.push(&encoded).await?;
            turn.current.steps.push(id.as_bytes().to_vec());
        }
        if changed || turn.current_id.is_none() {
            let wrapper = pb::ConversationTurnStructure {
                turn: Some(
                    pb::conversation_turn_structure::Turn::AgentConversationTurn(
                        turn.current.clone(),
                    ),
                ),
            };
            let mut encoded = Vec::new();
            wrapper.encode(&mut encoded)?;
            let id = self
                .sync
                .persist_turn(turn.ephemeral_turn_id.as_ref(), &encoded)
                .await?;
            turn.ephemeral_turn_id = Some(id.clone());
            turn.current_id = Some(id);
        }
        let mut ids = turn.preceding.clone();
        ids.push(
            turn.current_id
                .clone()
                .ok_or_else(|| Error::Protocol("Cursor current Turn has no BlobID".into()))?,
        );
        Ok(ids)
    }

    async fn ensure_turn(&mut self, mode: i32) -> Result<()> {
        if self.turns_initialized {
            return Ok(());
        }
        self.turns_initialized = true;
        let base_ids = self
            .base
            .turns
            .iter()
            .map(|id| BlobId::from_bytes(id))
            .collect::<Result<Vec<_>>>()?;
        if let Some(mut user) = self.turn_user.clone() {
            user.mode = mode;
            if user.conversation_state_blob_id.is_empty() {
                let encoded_state = self.initial_base.encode_to_vec();
                let state_id = self.sync.push(&encoded_state).await?;
                user.conversation_state_blob_id = state_id.as_bytes().to_vec();
            }
            let mut encoded = Vec::new();
            user.encode(&mut encoded)?;
            let user_id = self.sync.push(&encoded).await?;
            self.turn = Some(TurnFrontier {
                preceding: base_ids,
                current_id: None,
                ephemeral_turn_id: None,
                current: pb::AgentConversationTurnStructure {
                    user_message: user_id.as_bytes().to_vec(),
                    steps: Vec::new(),
                    request_id: Some(self.sync.request_id().into()),
                    encrypted_model: None,
                    dynamic_tool_count: None,
                    send_message_step_indices: Vec::new(),
                },
            });
            return Ok(());
        }
        let Some((current_id, preceding)) = base_ids.split_last() else {
            return Ok(());
        };
        let data = self.sync.get(current_id).await?.ok_or_else(|| {
            Error::Protocol(format!(
                "missing current Turn Blob {}",
                current_id.to_base64()
            ))
        })?;
        let wrapper = pb::ConversationTurnStructure::decode(data.as_slice())?;
        let Some(pb::conversation_turn_structure::Turn::AgentConversationTurn(current)) =
            wrapper.turn
        else {
            return Err(Error::Protocol(
                "current Cursor Turn is not an agent conversation turn".into(),
            ));
        };
        self.turn = Some(TurnFrontier {
            preceding: preceding.to_vec(),
            current_id: Some(current_id.clone()),
            ephemeral_turn_id: None,
            current,
        });
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use std::{collections::HashMap, sync::Arc, time::Duration};

    use super::*;
    use crate::{
        cursor::{
            checkpoint::StepBuffer,
            protocol::connect,
            remote_host::history::decode_conversation_blobs,
            services::{blob_sync::BlobSynchronizer, observability::CursorTraceRecorder},
            tools::{
                edit,
                runtime::{ExecStage, PendingExec},
                tool_call_result,
            },
            transport::{OutputHub, TransportHandle},
        },
        model::ToolCall,
        storage::Store,
    };

    fn write(path: &str, before: Option<&str>, after: &str) -> PendingSteps {
        let call = ToolCall {
            index: 0,
            call_id: "write".into(),
            model_call_id: "model".into(),
            name: "Write".into(),
            arguments_text: String::new(),
            argument_error: None,
            arguments: serde_json::json!({"path": path, "contents": after}),
        };
        let result = match before {
            None => pb::read_result::Result::FileNotFound(Default::default()),
            Some(raw) => pb::read_result::Result::Success(pb::ReadSuccess {
                output: Some(pb::read_success::Output::Content(raw.into())),
                file_size: raw.len() as i64,
                ..Default::default()
            }),
        };
        let edit = edit::after_read(
            &call,
            &pb::ReadResult {
                result: Some(result),
            },
        )
        .unwrap();
        let completion = tool_call_result::from_exec(
            PendingExec {
                call,
                context: Default::default(),
                started_at_ms: 0,
                stdout: String::new(),
                stderr: String::new(),
                stage: ExecStage::EditWrite(edit),
            },
            &pb::exec_client_message::Message::WriteResult(pb::WriteResult {
                result: Some(pb::write_result::Result::Success(pb::WriteSuccess {
                    path: path.into(),
                    ..Default::default()
                })),
            }),
        )
        .unwrap();
        let Some(pb::tool_call::Tool::EditToolCall(tool)) = &completion.tool_call().tool else {
            panic!()
        };
        let Some(pb::edit_result::Result::Success(success)) = &tool.result.as_ref().unwrap().result
        else {
            panic!()
        };
        assert!(
            success.before_full_file_content.is_none()
                && success.after_full_file_content.is_empty()
        );
        let mut buffer = StepBuffer::default();
        buffer.tool_completed(completion);
        buffer.take()
    }

    #[tokio::test]
    async fn checkpoint_recovers_original_bytes_separately_from_the_tool_diff() {
        let store = Store::connect("sqlite::memory:").await.unwrap();
        let (commands, _rx) = tokio::sync::mpsc::channel(16);
        let handle = TransportHandle::new(
            "review".into(),
            commands,
            Arc::new(OutputHub::default()),
            CursorTraceRecorder::detached(),
            Default::default(),
        );
        let mut output = handle.subscribe();
        let sync = BlobSynchronizer::new("review".into(), store.clone(), handle);
        let mut builder = CheckpointBuilder::new(store, sync.clone(), None, None);
        builder.turn_user = Some(Default::default());
        let mut blobs = HashMap::new();
        let publish = async {
            let a = builder
                .settled(&[], 1, &write("index.html", Some("old\r\n"), "first"))
                .await
                .unwrap();
            let b = builder
                .settled(&[], 1, &write("index.html", Some("first"), "last"))
                .await
                .unwrap();
            assert_eq!(a.root_prompt_messages_json, b.root_prompt_messages_json);
            builder
                .settled(&[], 1, &write("empty", Some(""), "text"))
                .await
                .unwrap();
            builder
                .settled(&[], 1, &write("new", None, "file"))
                .await
                .unwrap()
        };
        tokio::pin!(publish);
        let state = loop {
            tokio::select! {
                state = &mut publish => break state,
                frame = tokio::time::timeout(Duration::from_secs(10), output.recv()) => {
                    let data = frame.unwrap().unwrap();
                    let (_, payload) = connect::decode_frames(&data).unwrap().into_iter().next().unwrap();
                    let message = pb::AgentServerMessage::decode(payload).unwrap();
                    let Some(pb::agent_server_message::Message::KvServerMessage(kv)) = message.message else {panic!()};
                    let Some(pb::kv_server_message::Message::SetBlobArgs(set)) = kv.message else {panic!()};
                    blobs.insert(set.blob_id, set.blob_data);
                    sync.handle_client(pb::KvClientMessage {
                        id: kv.id, message: Some(pb::kv_client_message::Message::SetBlobResult(Default::default()))
                    }).await.unwrap();
                }
            }
        };
        let files = decode_conversation_blobs(&state, &blobs).file_states;
        assert!(files.values().all(|f| f.known));
        assert_eq!(
            files["index.html"].initial_bytes.as_deref(),
            Some(&b"old\r\n"[..])
        );
        assert_eq!(
            blobs[files["index.html"].content_blob_id.as_ref().unwrap()],
            b"last"
        );
        assert_eq!(files["empty"].initial_bytes, Some(vec![]));
        assert_eq!(files["new"].initial_bytes, None);
        blobs.insert(
            state.file_states_v2["index.html"]
                .initial_content
                .clone()
                .unwrap(),
            b"wrong".to_vec(),
        );
        assert!(!decode_conversation_blobs(&state, &blobs).file_states["index.html"].known);
    }
}
