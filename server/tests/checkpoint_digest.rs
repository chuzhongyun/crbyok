//! Verifies the checkpoint digest chain: a checkpoint's digest commits to its
//! parent and to the messages it adds, so appends cost the additions only and a
//! rewind can still prove that a prefix matches.
//!
//! These are the behaviours `docs/2.0-plan.md` section 3 requires ("Compute a
//! checkpoint rolling digest from `parent_checkpoint_digest +
//! ordered_new_message_digests`"); before this suite nothing covered the chain.
#[path = "support/fixtures.rs"]
mod fixtures;

use crbyok_server::{
    model::{
        CanonicalMessage, CheckpointId, ConversationId, ModelSpec, PreparedRun, PromptSpec,
        RunAction, RunId, RunKind,
    },
    storage::Store,
};
use fixtures::{temp_store, user};

fn run(conversation: &ConversationId, id: &str, base: CheckpointId) -> PreparedRun {
    PreparedRun {
        run_id: RunId::new(id),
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

/// Ensures the conversation exists and claims it for `run_id`.
///
/// Every mutating append requires the calling Run to own the conversation, so
/// this mirrors what `compile::prepare` does before a Run starts.
async fn begin(
    store: &Store,
    conversation: &str,
    run_id: &str,
) -> (ConversationId, RunId, CheckpointId) {
    let conversation_id = ConversationId::new(conversation);
    let head = store
        .ensure_conversation(&conversation_id)
        .await
        .expect("root checkpoint");
    store
        .claim_run(&run(&conversation_id, run_id, head))
        .await
        .expect("run claim");
    (conversation_id, RunId::new(run_id), head)
}

async fn history(store: &Store, checkpoint: CheckpointId) -> Vec<CanonicalMessage> {
    store
        .load_checkpoint_messages(checkpoint)
        .await
        .expect("history load")
}

#[tokio::test]
async fn appending_two_messages_at_once_equals_appending_them_in_sequence() {
    let (_directory, store) = temp_store().await;

    let (bulk_conversation, bulk_run, bulk_base) = begin(&store, "bulk", "bulk-run").await;
    let first = user("m1", "one");
    let second = user("m2", "two");
    let bulk_head = store
        .append_checkpoint(
            &bulk_conversation,
            &bulk_run,
            bulk_base,
            &[first.clone(), second.clone()],
        )
        .await
        .expect("bulk append");

    let (step_conversation, step_run, step_base) = begin(&store, "step", "step-run").await;
    let middle = store
        .append_checkpoint(
            &step_conversation,
            &step_run,
            step_base,
            std::slice::from_ref(&first),
        )
        .await
        .expect("first append");
    let step_head = store
        .append_checkpoint(
            &step_conversation,
            &step_run,
            middle,
            std::slice::from_ref(&second),
        )
        .await
        .expect("second append");

    // Folding is a pure function of the parent digest and the ordered
    // additions, so batching and stepping must produce the same history.
    assert_eq!(
        history(&store, bulk_head).await,
        history(&store, step_head).await
    );
}

#[tokio::test]
async fn prefix_match_rewinds_every_committed_turn() {
    let (_directory, store) = temp_store().await;
    let (conversation, run, base) = begin(&store, "rewind", "rewind-run").await;

    let turn: Vec<CanonicalMessage> = (0..6)
        .map(|index| user(&format!("m{index}"), &format!("message {index}")))
        .collect();
    let mut head = base;
    for message in &turn {
        head = store
            .append_checkpoint(&conversation, &run, head, std::slice::from_ref(message))
            .await
            .expect("turn append");
    }

    assert_eq!(
        store
            .match_checkpoint_prefix(&conversation, base, &turn)
            .await
            .unwrap(),
        (head, turn.len())
    );
}

#[tokio::test]
async fn prefix_match_stops_at_the_first_divergence() {
    let (_directory, store) = temp_store().await;
    let (conversation, run, base) = begin(&store, "diverge", "diverge-run").await;

    let committed = user("m1", "one");
    let after = store
        .append_checkpoint(&conversation, &run, base, std::slice::from_ref(&committed))
        .await
        .expect("append");

    // The client resends the same first message but a different second one.
    let resent = vec![committed, user("m2", "different")];
    assert_eq!(
        store
            .match_checkpoint_prefix(&conversation, base, &resent)
            .await
            .unwrap(),
        (after, 1)
    );
}

#[tokio::test]
async fn a_message_on_an_abandoned_branch_is_appended_again() {
    let (_directory, store) = temp_store().await;
    let (conversation, run, base) = begin(&store, "branch", "branch-run").await;

    // Commit a branch, then replace the history so that branch is orphaned.
    let abandoned = user("shared-id", "abandoned text");
    let branch = store
        .append_checkpoint(&conversation, &run, base, std::slice::from_ref(&abandoned))
        .await
        .expect("branch append");
    let replacement = user("kept", "kept text");
    let current = store
        .replace_checkpoint(
            &conversation,
            &run,
            branch,
            std::slice::from_ref(&replacement),
        )
        .await
        .expect("replacement");

    // The orphaned row still exists in `messages`, so a conversation-wide
    // duplicate check would report the message as present and skip the append.
    let (next, appended) = store
        .append_message_once(&conversation, &run, current, &abandoned)
        .await
        .expect("append after branch replacement");
    assert!(appended, "the abandoned message is not in the live history");
    assert_ne!(next, current);
    assert_eq!(history(&store, next).await, vec![replacement, abandoned]);
}

#[tokio::test]
async fn a_batched_checkpoint_matches_as_one_prefix_step() {
    let (_directory, store) = temp_store().await;
    let (conversation, run, base) = begin(&store, "batched", "batched-run").await;

    let first = user("m1", "one");
    let second = user("m2", "two");
    let (head, inserted) = store
        .append_messages_once(&conversation, &run, base, &[first.clone(), second.clone()])
        .await
        .expect("batched append");
    assert_eq!(inserted, vec![first.clone(), second.clone()]);

    // The whole checkpoint is one prefix step, because a retry resends the
    // request that produced it, never half of it.
    assert_eq!(
        store
            .match_checkpoint_prefix(&conversation, base, &[first.clone(), second.clone()])
            .await
            .unwrap(),
        (head, 2)
    );

    // A third message extends the resend, so the match still covers the batch.
    let third = user("m3", "three");
    assert_eq!(
        store
            .match_checkpoint_prefix(&conversation, base, &[first.clone(), second, third])
            .await
            .unwrap(),
        (head, 2)
    );

    // Half a checkpoint is not a match: committing it again at `base` would
    // reuse the sibling checkpoint's digest and be rejected by the store.
    assert_eq!(
        store
            .match_checkpoint_prefix(&conversation, base, &[first])
            .await
            .unwrap(),
        (base, 0)
    );
}

#[tokio::test]
async fn re_appending_a_committed_batch_is_a_no_op() {
    let (_directory, store) = temp_store().await;
    let (conversation, run, base) = begin(&store, "batched-dup", "batched-dup-run").await;

    let batch = vec![user("m1", "one"), user("m2", "two")];
    let (head, first_insert) = store
        .append_messages_once(&conversation, &run, base, &batch)
        .await
        .expect("batched append");
    assert_eq!(first_insert.len(), 2);

    let (again, second_insert) = store
        .append_messages_once(&conversation, &run, head, &batch)
        .await
        .expect("duplicate batch append");
    assert!(second_insert.is_empty());
    assert_eq!(again, head);
    assert_eq!(history(&store, head).await, batch);
}

#[tokio::test]
async fn a_message_repeated_inside_one_batch_is_inserted_once() {
    let (_directory, store) = temp_store().await;
    let (conversation, run, base) = begin(&store, "batch-repeat", "batch-repeat-run").await;

    let message = user("m1", "one");
    let (head, inserted) = store
        .append_messages_once(
            &conversation,
            &run,
            base,
            &[message.clone(), message.clone()],
        )
        .await
        .expect("batched append");
    assert_eq!(inserted, vec![message.clone()]);
    assert_eq!(history(&store, head).await, vec![message]);
}

#[tokio::test]
async fn re_appending_an_identical_message_is_a_no_op() {
    let (_directory, store) = temp_store().await;
    let (conversation, run, base) = begin(&store, "dup", "dup-run").await;
    let message = user("same", "same text");

    let (head, appended) = store
        .append_message_once(&conversation, &run, base, &message)
        .await
        .expect("first append");
    assert!(appended);

    // Re-appending detects the message in the lineage and reports the current
    // head unchanged instead of growing the history.
    let (again, appended) = store
        .append_message_once(&conversation, &run, head, &message)
        .await
        .expect("duplicate append");
    assert!(!appended);
    assert_eq!(again, head);
    assert_eq!(history(&store, head).await, vec![message]);
}

#[tokio::test]
async fn reusing_a_message_id_with_different_content_is_rejected() {
    let (_directory, store) = temp_store().await;
    let (conversation, run, base) = begin(&store, "conflict", "conflict-run").await;

    let (head, _) = store
        .append_message_once(&conversation, &run, base, &user("same", "first text"))
        .await
        .expect("first append");

    // A different body hashes differently, so it is a new message rather than
    // a duplicate. The identity conflict surfaces where messages are written,
    // not in the digest lookup.
    let error = store
        .append_message_once(&conversation, &run, head, &user("same", "second text"))
        .await
        .expect_err("changed content must be rejected");
    assert!(error.to_string().contains("reused with different content"));
}
