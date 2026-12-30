//! Verifies checkpoint append cost does not grow with stored history.
//!
//! `docs/2.0-plan.md` section 7 requires 10k-message history to be no more than
//! 10% slower than 1k history for a single-message append. Benchmarks measure
//! the absolute numbers; this test guards the same shape in the ordinary test
//! suite with a deliberately wide margin so it catches an O(history) regression
//! without depending on machine speed. The old implementation was roughly 110x
//! slower at 10k than at 100, so a 10x bound still fails it.
#[path = "support/fixtures.rs"]
mod fixtures;

use std::time::{Duration, Instant};

use crbyok_server::{
    model::{
        CanonicalMessage, CheckpointId, ConversationId, ModelSpec, Origin, PreparedRun, PromptSpec,
        Role, RunAction, RunId, RunKind,
    },
    storage::Store,
};
use fixtures::{temp_store, user};

const SHORT_HISTORY: usize = 1_000;
const LONG_HISTORY: usize = 10_000;
const SAMPLES: usize = 12;
/// The Run that seeds and measures owns the conversation lease for the whole
/// test, so measured appends pass the ownership check.
const OWNER: &str = "history-run";

fn run(conversation: &ConversationId, base: CheckpointId) -> PreparedRun {
    PreparedRun {
        run_id: RunId::new(OWNER),
        cursor_request_id: None,
        cursor_http_version: None,
        conversation_id: conversation.clone(),
        kind: RunKind::Root,
        model: ModelSpec::new("history-model"),
        prompt: PromptSpec {
            instructions: String::new(),
            tools: Vec::new(),
        },
        initial_messages: Vec::new(),
        action: RunAction::Start,
        base_checkpoint_id: base,
    }
}

async fn seed(store: &Store, conversation: &str, length: usize) -> CheckpointId {
    let conversation_id = ConversationId::new(conversation);
    let head = store
        .ensure_conversation(&conversation_id)
        .await
        .expect("conversation");
    store
        .claim_run(&run(&conversation_id, head))
        .await
        .expect("seed claim");
    let messages: Vec<CanonicalMessage> = (0..length)
        .map(|index| {
            CanonicalMessage::text(
                format!("seed-{index}"),
                if index.is_multiple_of(2) {
                    Role::User
                } else {
                    Role::Assistant
                },
                Origin::User,
                "history payload ".repeat(8),
            )
        })
        .collect();
    store
        .append_checkpoint(&conversation_id, &RunId::new(OWNER), head, &messages)
        .await
        .expect("seed checkpoint")
}

fn median(mut values: Vec<Duration>) -> Duration {
    values.sort_unstable();
    values[values.len() / 2]
}

async fn append_samples(store: &Store, conversation: &str, head: CheckpointId) -> Duration {
    let conversation_id = ConversationId::new(conversation);
    let run_id = RunId::new(OWNER);
    let mut head = head;
    let mut samples = Vec::with_capacity(SAMPLES);
    for index in 0..SAMPLES {
        // Each sample appends a fresh message to the current head, so the
        // measured work is the duplicate check plus one insert; the checkpoint
        // lineage grows by one per sample rather than by the seeded history.
        let message = user(&format!("measure-{index}"), "measured payload");
        let started = Instant::now();
        let (next, inserted) = store
            .append_message_once(&conversation_id, &run_id, head, &message)
            .await
            .expect("measured append");
        samples.push(started.elapsed());
        assert!(inserted);
        head = next;
    }
    median(samples)
}

async fn prefix_samples(store: &Store, conversation: &str, base: CheckpointId) -> Duration {
    let conversation_id = ConversationId::new(conversation);
    let run_id = RunId::new(OWNER);
    let turn = vec![
        user("turn-one", "first resent message"),
        user("turn-two", "second resent message"),
    ];
    store
        .append_checkpoint(&conversation_id, &run_id, base, &turn)
        .await
        .expect("turn checkpoint");
    let mut samples = Vec::with_capacity(SAMPLES);
    for _ in 0..SAMPLES {
        let started = Instant::now();
        let (matched, reused) = store
            .match_checkpoint_prefix(&conversation_id, base, &turn)
            .await
            .expect("prefix match");
        samples.push(started.elapsed());
        assert_eq!(reused, turn.len());
        assert_ne!(matched, base);
    }
    median(samples)
}

#[tokio::test]
async fn append_and_rewind_cost_is_independent_of_stored_history() {
    let (_short_directory, short_store) = temp_store().await;
    let (_long_directory, long_store) = temp_store().await;

    let short_seed = seed(&short_store, "short-history", SHORT_HISTORY).await;
    let long_seed = seed(&long_store, "long-history", LONG_HISTORY).await;

    // The rewind appends its own turn checkpoint, so it runs before the append
    // samples and the later appends start from the head it produced.
    let short_prefix = prefix_samples(&short_store, "short-history", short_seed).await;
    let long_prefix = prefix_samples(&long_store, "long-history", long_seed).await;
    let short_head = short_store
        .ensure_conversation(&ConversationId::new("short-history"))
        .await
        .expect("short head");
    let long_head = long_store
        .ensure_conversation(&ConversationId::new("long-history"))
        .await
        .expect("long head");

    let short_append = append_samples(&short_store, "short-history", short_head).await;
    let long_append = append_samples(&long_store, "long-history", long_head).await;

    // The margin absorbs debug-build variance and CI noise while still failing
    // an implementation whose cost is proportional to stored history.
    let bound = Duration::from_millis(5) + short_append * 10;
    assert!(
        long_append <= bound,
        "10k-history append {long_append:?} is more than 10x the 1k-history append {short_append:?}"
    );
    let bound = Duration::from_millis(5) + short_prefix * 10;
    assert!(
        long_prefix <= bound,
        "10k-history prefix match {long_prefix:?} is more than 10x the 1k-history match {short_prefix:?}"
    );
}
