//! Verifies Conversation leases, heartbeat renewal, and startup convergence.
//!
//! A lease replaced `conversations.active_run_id` so ownership is a single row
//! with an explicit heartbeat; no Run survives a process restart, so startup
//! must interrupt what the previous process left `running` and clear every
//! lease. These cases pin the behaviours `docs/2.0-plan.md` Stage 3 requires.
#[path = "support/fixtures.rs"]
mod fixtures;

use std::collections::HashSet;

use crbyok_server::{
    model::{
        CanonicalMessage, CheckpointId, ConversationId, ModelSpec, Origin, PreparedRun, PromptSpec,
        Role, RunAction, RunId, RunKind,
    },
    storage::{RecoveryReport, RunStatus, Store, LEASE_TTL_MS},
};
use fixtures::temp_store;
use tokio::task::JoinSet;

fn prepared(conversation: &ConversationId, run: &str, base: CheckpointId) -> PreparedRun {
    PreparedRun {
        run_id: RunId::new(run),
        cursor_request_id: None,
        cursor_http_version: None,
        conversation_id: conversation.clone(),
        kind: RunKind::Root,
        model: ModelSpec::new("test-model"),
        prompt: PromptSpec {
            instructions: String::new(),
            tools: Vec::new(),
        },
        initial_messages: Vec::new(),
        action: RunAction::Start,
        base_checkpoint_id: base,
    }
}

async fn begin(
    store: &Store,
    conversation: &str,
    run: &str,
) -> (ConversationId, RunId, CheckpointId) {
    let conversation_id = ConversationId::new(conversation);
    let head = store.ensure_conversation(&conversation_id).await.unwrap();
    store
        .claim_run(&prepared(&conversation_id, run, head))
        .await
        .unwrap();
    (conversation_id, RunId::new(run), head)
}

async fn insert_running_call(store: &Store, run: &RunId, conversation: &ConversationId) {
    sqlx::query(
        "INSERT INTO llm_calls(
            call_id, run_id, conversation_id, provider_call_index,
            provider_type, provider_url, request_type, request_url,
            model_id, display_name, status,
            created_at_ms, message_count, tool_count, detailed
         ) VALUES (
            ?, ?, ?, 0,
            'openai-chat', 'https://example.com/v1',
            'openai-chat', 'https://example.com/v1/chat/completions',
            'model', 'Model', 'running',
            unixepoch('subsec') * 1000, 1, 0, 0
         )",
    )
    .bind(format!("{run}:0"))
    .bind(run.as_str())
    .bind(conversation.as_str())
    .execute(store.pool())
    .await
    .unwrap();
}

#[tokio::test]
async fn finishing_a_run_releases_its_lease() {
    let (_directory, store) = temp_store().await;
    let (conversation, run, _) = begin(&store, "release", "release-run").await;

    let lease = store.lease(&conversation).await.unwrap().expect("claimed");
    assert_eq!(lease.run_id, run);
    assert_eq!(lease.owner_id, store.instance_id());
    assert_eq!(lease.expires_at_ms - lease.heartbeat_at_ms, LEASE_TTL_MS);

    assert!(store
        .finish_run(&run, RunStatus::Completed, None, None)
        .await
        .unwrap());

    assert!(store.lease(&conversation).await.unwrap().is_none());
    assert!(store
        .conversation(&conversation)
        .await
        .unwrap()
        .unwrap()
        .active_run_id
        .is_none());
    // A second finish is not an ownership release, so it must not report one.
    assert!(!store
        .finish_run(&run, RunStatus::Completed, None, None)
        .await
        .unwrap());
}

#[tokio::test]
async fn heartbeat_renews_a_live_lease_and_reports_a_finished_one() {
    let (_directory, store) = temp_store().await;
    let (conversation, run, _) = begin(&store, "heartbeat", "heartbeat-run").await;

    sqlx::query(
        "UPDATE conversation_leases SET heartbeat_at_ms = 0, expires_at_ms = 0
         WHERE conversation_id = ?",
    )
    .bind(conversation.as_str())
    .execute(store.pool())
    .await
    .unwrap();

    assert!(store.heartbeat_lease(&run).await.unwrap());
    let lease = store
        .lease(&conversation)
        .await
        .unwrap()
        .expect("still owned");
    assert!(lease.heartbeat_at_ms > 0, "heartbeat must move forward");
    assert_eq!(lease.expires_at_ms - lease.heartbeat_at_ms, LEASE_TTL_MS);

    store
        .finish_run(&run, RunStatus::Completed, None, None)
        .await
        .unwrap();
    assert!(
        !store.heartbeat_lease(&run).await.unwrap(),
        "a finished Run must not be able to renew ownership"
    );
}

#[tokio::test]
async fn startup_recovery_interrupts_stale_state_and_clears_leases() {
    let (_directory, store) = temp_store().await;
    let (conversation, run, head) = begin(&store, "recovery", "recovery-run").await;
    insert_running_call(&store, &run, &conversation).await;
    sqlx::query(
        "INSERT INTO tool_rounds(round_id, run_id, base_checkpoint_id, assistant_json,
            status, created_at_ms, updated_at_ms)
         VALUES ('recovery-round', ?, ?, '{}', 'pending', 0, 0)",
    )
    .bind(run.as_str())
    .bind(head.0)
    .execute(store.pool())
    .await
    .unwrap();
    sqlx::query(
        "INSERT INTO tool_round_calls(
            round_id, call_index, call_id, model_call_id, name, arguments_json, status
         ) VALUES ('recovery-round', 0, 'recovery-call', 'model-call', 'Read', '{}', 'pending')",
    )
    .execute(store.pool())
    .await
    .unwrap();

    let report = store.recover_interrupted_runs().await.unwrap();
    assert_eq!(
        report,
        RecoveryReport {
            interrupted_runs: 1,
            interrupted_llm_calls: 1,
            interrupted_tool_rounds: 1,
            cleared_leases: 1,
        }
    );

    let run_status: String = sqlx::query_scalar("SELECT status FROM runs WHERE run_id = ?")
        .bind(run.as_str())
        .fetch_one(store.pool())
        .await
        .unwrap();
    assert_eq!(run_status, "interrupted");
    let call_status: String = sqlx::query_scalar("SELECT status FROM llm_calls WHERE run_id = ?")
        .bind(run.as_str())
        .fetch_one(store.pool())
        .await
        .unwrap();
    assert_eq!(call_status, "error");
    let round_status: String =
        sqlx::query_scalar("SELECT status FROM tool_rounds WHERE round_id = 'recovery-round'")
            .fetch_one(store.pool())
            .await
            .unwrap();
    assert_eq!(round_status, "interrupted");
    let call_row: String =
        sqlx::query_scalar("SELECT status FROM tool_round_calls WHERE call_id = 'recovery-call'")
            .fetch_one(store.pool())
            .await
            .unwrap();
    assert_eq!(call_row, "interrupted");
    assert!(store.lease(&conversation).await.unwrap().is_none());

    // Recovery is idempotent: a clean process must not rewrite history.
    assert!(store.recover_interrupted_runs().await.unwrap().is_empty());

    // The Conversation is claimable again without waiting for a lease timeout.
    store
        .claim_run(&prepared(&conversation, "recovery-next", head))
        .await
        .unwrap();
    assert_eq!(
        store
            .lease(&conversation)
            .await
            .unwrap()
            .unwrap()
            .run_id
            .as_str(),
        "recovery-next"
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn concurrent_conversations_keep_ownership_and_recovery_consistent() {
    const CONVERSATIONS: usize = 32;
    const ROUNDS: usize = 8;

    let (_directory, store) = temp_store().await;
    let mut tasks = JoinSet::new();
    for index in 0..CONVERSATIONS {
        let store = store.clone();
        tasks.spawn(async move {
            let conversation = ConversationId::new(format!("chaos-{index}"));
            let mut checkpoint = store.ensure_conversation(&conversation).await.unwrap();
            for round in 0..ROUNDS {
                let run = RunId::new(format!("chaos-{index}-{round}"));
                store
                    .claim_run(&prepared(&conversation, run.as_str(), checkpoint))
                    .await
                    .unwrap();
                assert!(store.heartbeat_lease(&run).await.unwrap());
                let message = CanonicalMessage::text(
                    format!("chaos-{index}-{round}"),
                    Role::User,
                    Origin::User,
                    "payload",
                );
                let (next, inserted) = store
                    .append_message_once(&conversation, &run, checkpoint, &message)
                    .await
                    .unwrap();
                assert!(inserted, "each round commits a new message");
                checkpoint = next;
                // Leave the last Run running: startup recovery must converge it.
                if round + 1 < ROUNDS {
                    assert!(store
                        .finish_run(&run, RunStatus::Completed, None, None)
                        .await
                        .unwrap());
                }
            }
            (conversation, checkpoint)
        });
    }

    let mut clients = Vec::new();
    while let Some(result) = tasks.join_next().await {
        clients.push(result.unwrap());
    }

    let report = store.recover_interrupted_runs().await.unwrap();
    assert_eq!(report.interrupted_runs, CONVERSATIONS as u64);
    assert_eq!(report.cleared_leases, CONVERSATIONS as u64);

    let mut unique = HashSet::new();
    for (conversation, checkpoint) in clients {
        assert!(unique.insert(conversation.as_str().to_owned()));
        let messages = store.load_checkpoint_messages(checkpoint).await.unwrap();
        assert_eq!(messages.len(), ROUNDS, "no committed message was lost");
        assert!(store.lease(&conversation).await.unwrap().is_none());
    }
    let running: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM runs WHERE status = 'running'")
        .fetch_one(store.pool())
        .await
        .unwrap();
    assert_eq!(running, 0, "recovery leaves no Run claiming to be live");
}
