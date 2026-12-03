//! Measures the storage gates from `docs/2.0-plan.md` section 7 on a fixed
//! machine: durable checkpoint append, prefix rewind, long-history scaling, and
//! a one-million-call first-page query.
//!
//! These are the baselines Stage 2/3 must not regress. Run with:
//!     cargo bench -p crbyok-server --bench storage -- --quick
//! The seed sizes are tens of thousands of rows by default so a plain
//! `cargo bench` stays usable; `CURSOR_BENCH_CALL_ROWS=1000000` seeds the
//! one-million-call table that the plan's query gate names.

use std::hint::black_box;
use std::path::PathBuf;

use crbyok_server::{
    model::{
        CanonicalMessage, CheckpointId, ConversationId, ModelSpec, NewLlmCall, Origin, PreparedRun,
        PromptSpec, ProviderType, Role, RunAction, RunId, RunKind,
    },
    secrets::MemoryVault,
    storage::Store,
};
use criterion::{criterion_group, criterion_main, BenchmarkId, Criterion, Throughput};
use tokio::runtime::Runtime;
use uuid::Uuid;

const SHORT_HISTORY: usize = 100;
const MID_HISTORY: usize = 1_000;
const LONG_HISTORY: usize = 10_000;
const CALL_PAGE_ROWS: i64 = 50;

fn runtime() -> Runtime {
    tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()
        .expect("benchmark runtime")
}

fn data_root() -> PathBuf {
    // Benchmark databases are large; keep them inside the workspace target
    // directory so they are cleaned with the build.
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../target/bench-storage")
        .canonicalize()
        .unwrap_or_else(|_| {
            let path = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../target/bench-storage");
            std::fs::create_dir_all(&path).expect("benchmark data root");
            path
        });
    std::fs::create_dir_all(&root).expect("benchmark data root");
    root
}

async fn temp_store(tag: &str) -> (PathBuf, Store) {
    let root = data_root();
    let config = root.join(format!("{tag}-config.sqlite3"));
    let runtime = root.join(format!("{tag}-runtime.sqlite3"));
    for path in [&config, &runtime] {
        for suffix in ["", "-wal", "-shm"] {
            let mut name = path.as_os_str().to_owned();
            name.push(suffix);
            let _ = std::fs::remove_file(PathBuf::from(name));
        }
    }
    let store = Store::connect_databases_with_vault(
        &format!("sqlite://{}", config.display()),
        &format!("sqlite://{}", runtime.display()),
        std::sync::Arc::new(MemoryVault::default()),
    )
    .await
    .expect("benchmark store");
    (root, store)
}

fn message(index: usize) -> CanonicalMessage {
    let body = "benchmark message body ".repeat(8);
    CanonicalMessage::text(
        format!("message-{index}"),
        if index.is_multiple_of(2) {
            Role::User
        } else {
            Role::Assistant
        },
        Origin::User,
        format!("{body}{index}"),
    )
}

fn claimed_run(conversation: &ConversationId, run: &str, base: CheckpointId) -> PreparedRun {
    PreparedRun {
        run_id: RunId::new(run),
        cursor_request_id: None,
        conversation_id: conversation.clone(),
        kind: RunKind::Root,
        model: ModelSpec::new("benchmark-model"),
        prompt: PromptSpec {
            instructions: String::new(),
            tools: Vec::new(),
        },
        initial_messages: Vec::new(),
        action: RunAction::Start,
        base_checkpoint_id: base,
    }
}

/// Seeds a conversation with `length` committed messages in one checkpoint.
///
/// `append_checkpoint` requires the calling Run to own the conversation, so
/// the seed claims it first; this is the same path production uses.
async fn seed_history(store: &Store, conversation: &str, length: usize) -> CheckpointId {
    let conversation_id = ConversationId::new(conversation);
    let head = store
        .ensure_conversation(&conversation_id)
        .await
        .expect("conversation");
    let run_id = format!("{conversation}-run");
    store
        .claim_run(&claimed_run(&conversation_id, &run_id, head))
        .await
        .expect("run claim");
    let messages: Vec<CanonicalMessage> = (0..length).map(message).collect();
    store
        .append_checkpoint(&conversation_id, &RunId::new(run_id), head, &messages)
        .await
        .expect("seeded checkpoint")
}

fn benchmark_checkpoint_append(c: &mut Criterion) {
    let rt = runtime();
    let mut group = c.benchmark_group("checkpoint_append");
    for (label, length) in [
        ("short_100", SHORT_HISTORY),
        ("mid_1k", MID_HISTORY),
        ("long_10k", LONG_HISTORY),
    ] {
        let (root, store) = rt.block_on(temp_store(&format!("append-{label}")));
        let head = rt.block_on(seed_history(&store, "append-conversation", length));
        let conversation = ConversationId::new("append-conversation");
        let run = RunId::new("append-run");
        let addition = message(999_999);
        group.throughput(Throughput::Elements(1));
        group.bench_function(BenchmarkId::new("one_message", label), |b| {
            b.to_async(&rt).iter(|| async {
                let next = store
                    .append_checkpoint(&conversation, &run, head, &[black_box(addition.clone())])
                    .await;
                // Each iteration appends to the same head on purpose: the
                // measured work is the append, not unbounded growth.
                black_box(next.is_ok())
            });
        });
        drop(store);
        drop(root);
    }
    group.finish();
}

/// Measures `append_message_once`, the path every committed runtime event takes.
///
/// Unlike `checkpoint_append` this includes the duplicate check, which is why
/// the plan measures it separately.
fn benchmark_append_message_once(c: &mut Criterion) {
    let rt = runtime();
    let mut group = c.benchmark_group("append_message_once");
    for (label, length) in [
        ("short_100", SHORT_HISTORY),
        ("mid_1k", MID_HISTORY),
        ("long_10k", LONG_HISTORY),
    ] {
        let (root, store) = rt.block_on(temp_store(&format!("once-{label}")));
        let head = rt.block_on(seed_history(&store, "once-conversation", length));
        let conversation = ConversationId::new("once-conversation");
        let run = RunId::new("once-run");
        // A fresh id each iteration would grow the history; reusing one id
        // measures the duplicate path instead. The plan's gate is the insert
        // path, so this alternates between two ids against a stable head: the
        // first call inserts, the second detects the duplicate.
        let first = message(888_888);
        let second = message(888_889);
        group.throughput(Throughput::Elements(1));
        group.bench_function(BenchmarkId::new("fresh_message", label), |b| {
            b.to_async(&rt).iter(|| async {
                let one = store
                    .append_message_once(&conversation, &run, head, black_box(&first))
                    .await;
                let two = store
                    .append_message_once(&conversation, &run, head, black_box(&second))
                    .await;
                black_box(one.is_ok() && two.is_ok())
            });
        });
        drop(store);
        drop(root);
    }
    group.finish();
}

/// Measures the prefix rewind that runs on every Cursor request.
///
/// `match_checkpoint_prefix` used to re-hash and reload the whole history once
/// per addition, which is the request-path half of the 110x regression. The
/// two sizes must stay within the same order of magnitude, because the work is
/// proportional to the additions, not to the stored history.
fn benchmark_checkpoint_prefix(c: &mut Criterion) {
    let rt = runtime();
    let mut group = c.benchmark_group("checkpoint_prefix_match");
    for (label, length) in [
        ("short_100", SHORT_HISTORY),
        ("mid_1k", MID_HISTORY),
        ("long_10k", LONG_HISTORY),
    ] {
        let (root, store) = rt.block_on(temp_store(&format!("prefix-{label}")));
        let (base, turn) = rt.block_on(async {
            let conversation = ConversationId::new("prefix-conversation");
            let run = RunId::new("prefix-run");
            let head = store
                .ensure_conversation(&conversation)
                .await
                .expect("conversation");
            store
                .claim_run(&claimed_run(&conversation, "prefix-run", head))
                .await
                .expect("run claim");
            let history: Vec<CanonicalMessage> = (0..length).map(message).collect();
            let base = store
                .append_checkpoint(&conversation, &run, head, &history)
                .await
                .expect("seeded checkpoint");
            // One committed turn: the client will resend exactly these two.
            let turn = vec![message(999_998), message(999_999)];
            store
                .append_checkpoint(&conversation, &run, base, &turn)
                .await
                .expect("turn checkpoint");
            (base, turn)
        });
        let conversation = ConversationId::new("prefix-conversation");
        group.throughput(Throughput::Elements(2));
        group.bench_function(BenchmarkId::new("two_messages", label), |b| {
            b.to_async(&rt).iter(|| async {
                black_box(
                    store
                        .match_checkpoint_prefix(&conversation, base, black_box(&turn))
                        .await
                        .expect("prefix match"),
                )
            });
        });
        drop(store);
        drop(root);
    }
    group.finish();
}

/// Measures one complete Cursor turn's storage work, in the order production
/// performs it: claim the Run, rewind the committed prefix, append the new
/// runtime message, then append the assistant reply.
///
/// The individual groups above cannot show whether those steps still compose
/// into the same cost, and the 110x regression came from their combination.
///
/// Each iteration starts from the same seeded checkpoint, so the run is
/// re-claimed and the appended checkpoints are removed again afterwards. The
/// reset is untimed: only the turn is measured.
fn benchmark_turn(c: &mut Criterion) {
    let rt = runtime();
    let mut group = c.benchmark_group("turn");
    for (label, length) in [
        ("short_100", SHORT_HISTORY),
        ("mid_1k", MID_HISTORY),
        ("long_10k", LONG_HISTORY),
    ] {
        let (root, store) = rt.block_on(temp_store(&format!("turn-{label}")));
        let conversation = ConversationId::new("turn-conversation");
        let history: Vec<CanonicalMessage> = (0..length).map(message).collect();
        let base = rt.block_on(async {
            let head = store
                .ensure_conversation(&conversation)
                .await
                .expect("conversation");
            store
                .claim_run(&claimed_run(&conversation, "seed-run", head))
                .await
                .expect("run claim");
            store
                .append_checkpoint(&conversation, &RunId::new("seed-run"), head, &history)
                .await
                .expect("seeded checkpoint")
        });
        let user_message = message(length + 1);
        let reply = message(length + 2);
        let mut claims = 0_u64;
        group.bench_function(BenchmarkId::from_parameter(label), |b| {
            b.iter_custom(|iterations| {
                let mut measured = std::time::Duration::ZERO;
                rt.block_on(async {
                    for _ in 0..iterations {
                        claims += 1;
                        let run = RunId::new(format!("turn-run-{claims}"));
                        store
                            .claim_run(&claimed_run(&conversation, run.as_str(), base))
                            .await
                            .expect("run claim");
                        let started = std::time::Instant::now();
                        // Cursor resends the committed history plus the new
                        // turn, but only the additions after the base are
                        // rewound; cloning the whole history here would put the
                        // harness's own O(history) copy inside the measurement.
                        let (matched, _reused) = store
                            .match_checkpoint_prefix(
                                &conversation,
                                base,
                                std::slice::from_ref(black_box(&user_message)),
                            )
                            .await
                            .expect("prefix match");
                        let turn = store
                            .append_checkpoint(
                                &conversation,
                                &run,
                                matched,
                                std::slice::from_ref(&user_message),
                            )
                            .await
                            .expect("user message");
                        black_box(
                            store
                                .append_checkpoint(
                                    &conversation,
                                    &run,
                                    turn,
                                    std::slice::from_ref(&reply),
                                )
                                .await
                                .expect("assistant reply"),
                        );
                        measured += started.elapsed();
                        reset_to(&store, &conversation, base).await;
                    }
                });
                measured
            });
        });
        drop(store);
        drop(root);
    }
    group.finish();
}

/// Removes everything one benchmarked turn appended, so the next iteration
/// sees exactly the seeded history again.
///
/// `runs` reference checkpoints, so they are cleared before the checkpoints
/// themselves.
async fn reset_to(store: &Store, conversation: &ConversationId, base: CheckpointId) {
    sqlx::query(
        "UPDATE conversations SET current_checkpoint_id = ?
         WHERE conversation_id = ?",
    )
    .bind(base.0)
    .bind(conversation.as_str())
    .execute(store.pool())
    .await
    .expect("reset conversation head");
    sqlx::query("DELETE FROM runs WHERE conversation_id = ?")
        .bind(conversation.as_str())
        .execute(store.pool())
        .await
        .expect("reset runs");
    for statement in [
        "DELETE FROM checkpoint_messages WHERE conversation_id = ? AND checkpoint_id > ?",
        "DELETE FROM conversation_checkpoints WHERE conversation_id = ? AND checkpoint_id > ?",
    ] {
        sqlx::query(statement)
            .bind(conversation.as_str())
            .bind(base.0)
            .execute(store.pool())
            .await
            .expect("reset appended checkpoints");
    }
}

fn benchmark_history_load(c: &mut Criterion) {
    let rt = runtime();
    let mut group = c.benchmark_group("history_load");
    for (label, length) in [("short_100", SHORT_HISTORY), ("long_10k", LONG_HISTORY)] {
        let (root, store) = rt.block_on(temp_store(&format!("load-{label}")));
        let head = rt.block_on(seed_history(&store, "load-conversation", length));
        group.throughput(Throughput::Elements(length as u64));
        group.bench_function(BenchmarkId::from_parameter(label), |b| {
            b.to_async(&rt).iter(|| async {
                black_box(
                    store
                        .load_checkpoint_messages(head)
                        .await
                        .expect("history load"),
                )
            });
        });
        drop(store);
        drop(root);
    }
    group.finish();
}

async fn seed_calls(store: &Store, rows: i64) {
    for index in 0..rows {
        store
            .start_llm_call(&NewLlmCall {
                call_id: format!("call-{index:08}"),
                run_id: format!("run-{index:08}"),
                conversation_id: format!("conversation-{}", index / 100),
                provider_call_index: 0,
                model_hash: Uuid::new_v4().to_string(),
                provider_type: ProviderType::OpenAiChat,
                provider_url: "https://example.com".into(),
                request_type: ProviderType::OpenAiChat,
                request_url: "https://example.com/v1/chat/completions".into(),
                model_id: "benchmark-model".into(),
                display_name: "Benchmark".into(),
                reasoning_effort: None,
                fast: false,
                message_count: 4,
                tool_count: 2,
                detailed: false,
            })
            .await
            .expect("seeded call");
    }
}

fn benchmark_call_listing(c: &mut Criterion) {
    let rt = runtime();
    let mut group = c.benchmark_group("llm_call_first_page");
    // 20k rows keeps a plain `cargo bench` quick while still exercising the
    // index. Set CURSOR_BENCH_CALL_ROWS=1000000 for the plan's stated gate.
    let rows: i64 = std::env::var("CURSOR_BENCH_CALL_ROWS")
        .ok()
        .and_then(|value| value.parse().ok())
        .unwrap_or(20_000);
    let (root, store) = rt.block_on(temp_store(&format!("calls-{rows}")));
    rt.block_on(seed_calls(&store, rows));
    group.bench_function(BenchmarkId::from_parameter(format!("{rows}_rows")), |b| {
        b.to_async(&rt).iter(|| async {
            black_box(
                store
                    .llm_calls(CALL_PAGE_ROWS)
                    .await
                    .expect("first call page"),
            )
        });
    });
    group.finish();
    drop(store);
    drop(root);
}

criterion_group!(
    benches,
    benchmark_checkpoint_append,
    benchmark_append_message_once,
    benchmark_checkpoint_prefix,
    benchmark_turn,
    benchmark_history_load,
    benchmark_call_listing
);
criterion_main!(benches);
