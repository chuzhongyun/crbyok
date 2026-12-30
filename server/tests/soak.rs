//! Duration-bounded ownership and commit soak.
//!
//! The plan's soak gate (section 7) requires bounded queues and no lost
//! critical event. This test runs `CRBYOK_SOAK_SECONDS` (default 60) of
//! concurrent claim / heartbeat / checkpoint / finish cycles, leaves the final
//! Run of every conversation unclosed, then asserts startup recovery converges
//! them without losing a committed message or leaking a lease.
//!
//! It is `#[ignore]` so the ordinary suite stays fast:
//!     make soak
//!     CRBYOK_SOAK_SECONDS=120 cargo test -p crbyok-server --test soak -- --ignored --nocapture
//!
//! The 30-minute soak recorded in `docs/2.0-baselines.md` is this test with
//! `CRBYOK_SOAK_SECONDS=1800`.

#[path = "support/fixtures.rs"]
mod fixtures;

use std::{
    collections::HashSet,
    time::{Duration, Instant},
};

use crbyok_server::{
    model::{
        CanonicalMessage, CheckpointId, ConversationId, ModelSpec, Origin, PreparedRun, PromptSpec,
        Role, RunAction, RunId, RunKind,
    },
    storage::{RunStatus, Store},
};
use fixtures::temp_store;
use tokio::task::JoinSet;

const CONVERSATIONS: usize = 32;

/// Process resources sampled before and after the soak.
///
/// The plan's soak gate requires bounded queues and no task, file-descriptor,
/// or RSS growth. Queue depth is covered by the transport unit tests; these
/// three are process-wide and cheap to sample here.
struct Resources {
    alive_tasks: usize,
    open_fds: usize,
    max_rss_bytes: u64,
}

fn resources() -> Resources {
    Resources {
        alive_tasks: tokio::runtime::Handle::current()
            .metrics()
            .num_alive_tasks(),
        open_fds: open_file_descriptors(),
        max_rss_bytes: max_rss_bytes(),
    }
}

#[cfg(target_os = "macos")]
fn open_file_descriptors() -> usize {
    std::fs::read_dir("/dev/fd")
        .map(|entries| entries.count())
        .unwrap_or(0)
}

#[cfg(target_os = "linux")]
fn open_file_descriptors() -> usize {
    std::fs::read_dir("/proc/self/fd")
        .map(|entries| entries.count())
        .unwrap_or(0)
}

#[cfg(not(any(target_os = "macos", target_os = "linux")))]
fn open_file_descriptors() -> usize {
    0
}

#[cfg(unix)]
fn max_rss_bytes() -> u64 {
    // SAFETY: `getrusage` only writes into the struct passed to it.
    let mut usage: libc::rusage = unsafe { std::mem::zeroed() };
    if unsafe { libc::getrusage(libc::RUSAGE_SELF, &mut usage) } != 0 {
        return 0;
    }
    // macOS reports `ru_maxrss` in bytes; Linux reports kilobytes.
    #[cfg(target_os = "macos")]
    let bytes = usage.ru_maxrss as u64;
    #[cfg(not(target_os = "macos"))]
    let bytes = usage.ru_maxrss as u64 * 1024;
    bytes
}

#[cfg(not(unix))]
fn max_rss_bytes() -> u64 {
    0
}

fn soak_duration() -> Duration {
    let seconds = std::env::var("CRBYOK_SOAK_SECONDS")
        .ok()
        .and_then(|value| value.parse::<u64>().ok())
        .filter(|seconds| *seconds > 0)
        .unwrap_or(60);
    Duration::from_secs(seconds)
}

fn prepared(conversation: &ConversationId, run: &str, base: CheckpointId) -> PreparedRun {
    PreparedRun {
        run_id: RunId::new(run),
        cursor_request_id: None,
        cursor_http_version: None,
        conversation_id: conversation.clone(),
        kind: RunKind::Root,
        model: ModelSpec::new("soak-model"),
        prompt: PromptSpec {
            instructions: String::new(),
            tools: Vec::new(),
        },
        initial_messages: Vec::new(),
        action: RunAction::Start,
        base_checkpoint_id: base,
    }
}

struct SoakResult {
    conversation: ConversationId,
    checkpoint: CheckpointId,
    committed: usize,
}

async fn soak_conversation(store: Store, index: usize, deadline: Instant) -> SoakResult {
    let conversation = ConversationId::new(format!("soak-{index}"));
    let mut checkpoint = store
        .ensure_conversation(&conversation)
        .await
        .expect("soak conversation");
    let mut committed = 0;
    let mut round = 0_u64;

    while Instant::now() < deadline {
        let run = RunId::new(format!("soak-{index}-{round}"));
        store
            .claim_run(&prepared(&conversation, run.as_str(), checkpoint))
            .await
            .expect("claim in soak");
        assert!(
            store
                .heartbeat_lease(&run)
                .await
                .expect("heartbeat in soak"),
            "the Run still owns its lease"
        );
        let message = CanonicalMessage::text(
            format!("soak-{index}-{round}"),
            Role::User,
            Origin::User,
            "soak payload ".repeat(16),
        );
        let (next, inserted) = store
            .append_message_once(&conversation, &run, checkpoint, &message)
            .await
            .expect("append in soak");
        assert!(inserted, "each soak round commits a new message");
        checkpoint = next;
        assert!(
            store
                .finish_run(&run, RunStatus::Completed, None, None)
                .await
                .expect("finish in soak"),
            "the active Run is the one that finishes"
        );
        committed += 1;
        round += 1;
    }

    // Leave the final Run running so startup recovery, not a clean finish,
    // has to converge it.
    let run = RunId::new(format!("soak-{index}-{round}"));
    store
        .claim_run(&prepared(&conversation, run.as_str(), checkpoint))
        .await
        .expect("final claim in soak");
    let message = CanonicalMessage::text(
        format!("soak-{index}-final"),
        Role::User,
        Origin::User,
        "soak final payload",
    );
    let (checkpoint, inserted) = store
        .append_message_once(&conversation, &run, checkpoint, &message)
        .await
        .expect("final append in soak");
    assert!(inserted);
    committed += 1;

    SoakResult {
        conversation,
        checkpoint,
        committed,
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "duration-bounded soak; run with make soak"]
async fn concurrent_runs_soak_without_losing_commits_or_leases() {
    let (directory, store) = temp_store().await;
    let duration = soak_duration();
    let deadline = Instant::now() + duration;
    eprintln!(
        "soak: {CONVERSATIONS} conversations for {}s",
        duration.as_secs()
    );

    let baseline = resources();
    let started = Instant::now();
    let mut tasks = JoinSet::new();
    for index in 0..CONVERSATIONS {
        let store = store.clone();
        tasks.spawn(async move { soak_conversation(store, index, deadline).await });
    }

    let mut results = Vec::with_capacity(CONVERSATIONS);
    while let Some(result) = tasks.join_next().await {
        results.push(result.expect("soak worker joins"));
    }
    let elapsed = started.elapsed();
    let final_resources = resources();

    // The Run-per-round loop opens SQLite connections but must not accumulate
    // tasks or descriptors across thousands of rounds. The slack covers the
    // lazily opened pool connections and one extra sampler descriptor.
    assert!(
        final_resources.alive_tasks <= baseline.alive_tasks + 8,
        "soak leaked tasks: {} -> {}",
        baseline.alive_tasks,
        final_resources.alive_tasks
    );
    assert!(
        final_resources.open_fds <= baseline.open_fds + 16,
        "soak leaked file descriptors: {} -> {}",
        baseline.open_fds,
        final_resources.open_fds
    );
    assert!(
        final_resources.max_rss_bytes <= baseline.max_rss_bytes + 128 * 1024 * 1024,
        "soak RSS grew from {} to {} bytes",
        baseline.max_rss_bytes,
        final_resources.max_rss_bytes
    );

    let report = store
        .recover_interrupted_runs()
        .await
        .expect("startup recovery after soak");
    assert_eq!(
        report.interrupted_runs, CONVERSATIONS as u64,
        "every conversation left exactly one interrupted Run"
    );
    assert_eq!(
        report.cleared_leases, CONVERSATIONS as u64,
        "recovery clears every stale lease"
    );

    let mut unique = HashSet::new();
    let mut total_commits = 0_usize;
    for SoakResult {
        conversation,
        checkpoint,
        committed,
    } in results
    {
        assert!(unique.insert(conversation.as_str().to_owned()));
        let messages = store
            .load_checkpoint_messages(checkpoint)
            .await
            .expect("soak history loads");
        assert_eq!(
            messages.len(),
            committed,
            "no committed soak message was lost"
        );
        assert!(
            store
                .lease(&conversation)
                .await
                .expect("lease read")
                .is_none(),
            "recovery leaves no active lease"
        );
        total_commits += committed;
    }

    let running: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM runs WHERE status = 'running'")
        .fetch_one(store.pool())
        .await
        .expect("running count");
    assert_eq!(running, 0, "recovery leaves no Run claiming to be live");

    // WAL is the storage gate the plan names (steady runtime WAL ≤ 64 MiB).
    sqlx::query("PRAGMA wal_checkpoint(PASSIVE)")
        .execute(store.pool())
        .await
        .expect("passive checkpoint");
    let wal = directory.path().join("test.db-wal");
    let wal_bytes = std::fs::metadata(&wal).map(|meta| meta.len()).unwrap_or(0);
    assert!(
        wal_bytes <= 64 * 1024 * 1024,
        "runtime WAL grew to {wal_bytes} bytes"
    );

    eprintln!(
        "soak: {total_commits} commits across {CONVERSATIONS} conversations in {:.1}s, WAL {wal_bytes} bytes, \
         tasks {}->{}, fds {}->{}, max RSS {}->{} bytes",
        elapsed.as_secs_f64(),
        baseline.alive_tasks,
        final_resources.alive_tasks,
        baseline.open_fds,
        final_resources.open_fds,
        baseline.max_rss_bytes,
        final_resources.max_rss_bytes
    );
}
