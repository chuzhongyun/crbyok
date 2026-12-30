use super::*;
use sha2::{Digest, Sha256};
pub const NEW: &str = "fixture new";
pub const EMPTY_EDIT: &str = "empty file now has text";
pub fn workspace(dir: &std::path::Path) -> String {
    let root = dir.join("workspace");
    std::fs::create_dir(&root).unwrap();
    for (name, data) in [
        ("added.txt", NEW),
        ("empty.txt", EMPTY_EDIT),
        ("external.txt", "updated"),
        ("index.html", "<script>window.fixtureRan=true</script>"),
    ] {
        std::fs::write(root.join(name), data).unwrap();
    }
    root.canonicalize().unwrap().to_str().unwrap().to_string()
}
fn hash(s: &str) -> Vec<u8> {
    Sha256::digest(s.as_bytes()).to_vec()
}
pub fn files() -> pb::ConversationStateStructure {
    let mut state = pb::ConversationStateStructure::default();
    for (name, base, current) in [
        ("added.txt", None, NEW),
        ("empty.txt", Some(hash("")), EMPTY_EDIT),
        ("external.txt", Some(hash("missing")), "updated"),
    ] {
        state.file_states_v2.insert(
            name.into(),
            pb::FileStateStructure {
                initial_content: base,
                content: Some(hash(current)),
            },
        );
    }
    state
}
pub fn respond(mode: &str, frame: &TunnelFrame, root: &str, actions: &Actions) -> Option<Vec<u8>> {
    let name = frame.method.rsplit('/').next()?;
    match name {
        "InterruptTurn" if mode == "queue" => {
            let req = pb::InterruptAgentHostTurnRequest::decode(&frame.data[..]).unwrap();
            actions.lock().unwrap().push(json!({"stop": req.turn_id}));
            Some(
                pb::InterruptAgentHostTurnResponse {
                    interrupted: true,
                    ..Default::default()
                }
                .encode_to_vec(),
            )
        }
        "CancelQueuedTurn" if mode == "queue" => {
            let req = pb::CancelQueuedAgentHostTurnRequest::decode(&frame.data[..]).unwrap();
            actions.lock().unwrap().push(json!({"cancel": req.turn_id}));
            Some(
                pb::CancelQueuedAgentHostTurnResponse {
                    cancelled: true,
                    ..Default::default()
                }
                .encode_to_vec(),
            )
        }
        "GetSessionBlobs" if matches!(mode, "files" | "native" | "queue") => {
            let req = pb::GetAgentHostSessionBlobsRequest::decode(&frame.data[..]).unwrap();
            let mut res = pb::GetAgentHostSessionBlobsResponse::default();
            for id in req.blob_ids {
                if id == hash("") {
                    res.blobs.push(pb::AgentHostSessionBlob {
                        blob_id: id,
                        data: vec![],
                    });
                } else {
                    res.missing_blob_ids.push(id)
                }
            }
            Some(res.encode_to_vec())
        }
        "WatchSessionInteractions" if mode == "approval" => {
            let question = pb::agent_host_pending_interaction::Question::ExecApproval(
                pb::AgentHostApprovalRequest {
                    tool_call_id: "read-example".into(),
                    operation: Some(pb::AgentHostApprovalOperation {
                        details: Some(pb::agent_host_approval_operation::Details::Read(
                            pb::AgentHostApprovalReadDetails {
                                path: "example.txt".into(),
                                reason: None,
                            },
                        )),
                    }),
                },
            );
            let interactions = vec![pb::AgentHostPendingInteraction {
                interaction_id: "approval-one".into(),
                turn_id: "turn-one".into(),
                question: Some(question),
            }];
            Some(
                pb::WatchAgentHostSessionInteractionsEvent {
                    event: Some(
                        pb::watch_agent_host_session_interactions_event::Event::Snapshot(
                            pb::AgentHostSessionInteractionsSnapshot { interactions },
                        ),
                    ),
                }
                .encode_to_vec(),
            )
        }
        "RespondToInteraction" if mode == "approval" => {
            let req = pb::RespondToAgentHostInteractionRequest::decode(&frame.data[..]).unwrap();
            let Some(pb::respond_to_agent_host_interaction_request::Answer::ExecApproval(answer)) =
                req.answer
            else {
                return None;
            };
            let mut log = actions.lock().unwrap();
            let status = if log.is_empty() { 1 } else { 2 };
            log.push(json!({"id":req.interaction_id,"approved":answer.approved}));
            Some(pb::RespondToAgentHostInteractionResponse { status }.encode_to_vec())
        }
        "WatchSessionBackgroundWork" if mode == "tasks" => {
            let work = vec![pb::AgentHostBackgroundWork {
                id: "build-task".into(),
                kind: 1,
                state: 1,
                has_abort: true,
                ..Default::default()
            }];
            Some(
                pb::WatchAgentHostSessionBackgroundWorkEvent {
                    event: Some(
                        pb::watch_agent_host_session_background_work_event::Event::Snapshot(
                            pb::AgentHostSessionBackgroundWorkSnapshot { work },
                        ),
                    ),
                }
                .encode_to_vec(),
            )
        }
        "WatchAgentHostSessionShellOutput" if mode == "tasks" => {
            let out = pb::AgentHostShellOutputSnapshot {
                shell_id: "build-task".into(),
                state: pb::AgentHostShellLifecycleState::Running as i32,
                buffered_output: b"fixture output".to_vec(),
                ..Default::default()
            };
            Some(
                pb::WatchAgentHostSessionShellOutputEvent {
                    event: Some(
                        pb::watch_agent_host_session_shell_output_event::Event::Snapshot(out),
                    ),
                }
                .encode_to_vec(),
            )
        }
        "AbortBackgroundWork" if mode == "tasks" => {
            let req = pb::AbortAgentHostBackgroundWorkRequest::decode(&frame.data[..]).unwrap();
            actions.lock().unwrap().push(json!({"abort":req.work_id}));
            Some(
                pb::AbortAgentHostBackgroundWorkResponse {
                    aborted: true,
                    ..Default::default()
                }
                .encode_to_vec(),
            )
        }
        "ListSkills" => {
            let skill = pb::SkillDescriptor {
                name: "fixture".into(),
                folder_path: format!("{root}/skills"),
                enabled: true,
                ..Default::default()
            };
            Some(
                pb::ListAgentHostSkillsResponse {
                    skills: vec![pb::AgentHostSkill {
                        skill: Some(skill),
                        source: 2,
                        qualified_name: "fixture".into(),
                        ..Default::default()
                    }],
                    ..Default::default()
                }
                .encode_to_vec(),
            )
        }
        _ => None,
    }
}

pub fn organize(frame: &TunnelFrame, row: &mut pb::AgentHostSession, actions: &Actions) -> bool {
    let change = match frame.method.rsplit('/').next().unwrap_or_default() {
        "SetSessionTitle" => {
            let req = pb::SetAgentHostSessionTitleRequest::decode(&frame.data[..]).unwrap();
            assert_eq!(req.session_id, row.session_id);
            row.title = req.title;
            json!({"title": row.title})
        }
        "SetSessionPinned" => {
            let req = pb::SetAgentHostSessionPinnedRequest::decode(&frame.data[..]).unwrap();
            assert_eq!(req.session_id, row.session_id);
            row.marks.get_or_insert_default().pinned_at_ms = req.pinned.then_some(1);
            json!({"pinned":req.pinned})
        }
        "SetSessionArchived" => {
            let req = pb::SetAgentHostSessionArchivedRequest::decode(&frame.data[..]).unwrap();
            assert_eq!(req.session_id, row.session_id);
            row.marks.get_or_insert_default().is_archived = req.archived;
            json!({"archived":req.archived})
        }
        _ => return false,
    };
    actions.lock().unwrap().push(change);
    true
}
