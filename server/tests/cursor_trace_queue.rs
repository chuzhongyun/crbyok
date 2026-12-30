//! Verifies that Cursor trace persistence is ordered and detached from producers.

#[path = "support/fixtures.rs"]
mod fixtures;

use std::time::{Duration, Instant};

use bytes::Bytes;
use crbyok_server::{
    cursor::services::observability::CursorTraceService, storage::Store, tasks::TaskGroup,
};
use sqlx::{Connection, SqliteConnection};

#[tokio::test]
async fn trace_producers_do_not_wait_for_sqlite_and_artifacts_stay_ordered() {
    let directory = tempfile::tempdir().unwrap();
    let url = format!("sqlite://{}", directory.path().join("test.db").display());
    let store = Store::connect(&url).await.unwrap();
    store.set_detailed_logging(true).await.unwrap();
    let tasks = TaskGroup::new("trace-test");
    let traces = CursorTraceService::new(store.clone(), &tasks);
    let recorder = traces.recorder("trace-queue-order");
    recorder.begin(Some("conversation-1"), "local_byok", Some("model-1"), None);

    tokio::time::timeout(Duration::from_secs(2), async {
        loop {
            if store
                .cursor_trace("trace-queue-order")
                .await
                .unwrap()
                .is_some()
            {
                break;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .unwrap();

    let runtime_url = format!("sqlite://{}", store.database_path().display());
    let mut write_lock = SqliteConnection::connect(&runtime_url).await.unwrap();
    sqlx::query("BEGIN IMMEDIATE")
        .execute(&mut write_lock)
        .await
        .unwrap();
    recorder.request(
        "bidi_request",
        Bytes::from_static(b"request-0"),
        serde_json::json!({
            "append_seqno": 0,
            "accepted": true,
            "route_outcome": "local"
        }),
    );
    tokio::time::sleep(Duration::from_millis(25)).await;

    let started = Instant::now();
    let mut seqnos = (1..64).collect::<Vec<_>>();
    for pair in seqnos.chunks_mut(2) {
        pair.reverse();
    }
    for seqno in seqnos {
        recorder.request(
            "bidi_request",
            Bytes::from(format!("request-{seqno}")),
            serde_json::json!({
                "append_seqno": seqno,
                "accepted": true,
                "route_outcome": "local"
            }),
        );
    }
    recorder.finish(None);
    assert!(started.elapsed() < Duration::from_millis(100));
    sqlx::query("ROLLBACK")
        .execute(&mut write_lock)
        .await
        .unwrap();

    let artifacts = tokio::time::timeout(Duration::from_secs(5), async {
        loop {
            let artifacts = store
                .cursor_trace_artifacts("trace-queue-order")
                .await
                .unwrap();
            if artifacts.len() == 64 {
                break artifacts;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .unwrap();

    for (expected, artifact) in artifacts.iter().enumerate() {
        assert_eq!(artifact.seq, expected as i64);
        assert_eq!(artifact.metadata["append_seqno"], expected as i64);
    }
    let trace = store
        .cursor_trace("trace-queue-order")
        .await
        .unwrap()
        .unwrap();
    assert_eq!(trace.status, "completed");
    assert_eq!(
        trace.request_bytes,
        (0..64)
            .map(|seqno| format!("request-{seqno}").len() as i64)
            .sum::<i64>()
    );
}

#[tokio::test]
async fn shutdown_joins_the_trace_writer_without_waiting_for_the_queue_to_close() {
    let (_directory, store) = fixtures::temp_store().await;
    let tasks = TaskGroup::new("trace-test");
    let traces = CursorTraceService::new(store.clone(), &tasks);
    // The producer intentionally stays alive after shutdown starts: the writer
    // must stop on cancellation, not on the channel closing.
    let recorder = traces.recorder("trace-shutdown");
    recorder.begin(None, "local_byok", Some("model-1"), None);
    tokio::time::sleep(Duration::from_millis(20)).await;

    let started = Instant::now();
    let report = tasks.shutdown(Duration::from_secs(2)).await;

    assert_eq!(report.joined, 1);
    assert_eq!(report.aborted, 0);
    assert!(started.elapsed() < Duration::from_secs(1));
    drop(recorder);
}

#[tokio::test]
async fn events_for_disabled_detailed_logging_are_discarded_off_path() {
    let (_directory, store) = fixtures::temp_store().await;
    let tasks = TaskGroup::new("trace-test");
    let traces = CursorTraceService::new(store.clone(), &tasks);
    let recorder = traces.recorder("trace-disabled");

    recorder.begin(None, "local_byok", Some("model-1"), None);
    recorder.request(
        "bidi_request",
        Bytes::from_static(b"body"),
        serde_json::json!({"append_seqno": 0}),
    );

    tokio::time::sleep(Duration::from_millis(50)).await;
    assert!(store
        .cursor_trace("trace-disabled")
        .await
        .unwrap()
        .is_none());
}

#[tokio::test]
async fn saturated_content_queue_preserves_the_terminal_slot() {
    let (_dir, store) = fixtures::temp_store().await;
    store.set_detailed_logging(true).await.unwrap();
    let tasks = TaskGroup::new("saturated");
    let service = CursorTraceService::new(store.clone(), &tasks);
    let rec = service.recorder("busy");
    rec.begin(None, "local_byok", None, None);
    rec.response_started(200);
    for _ in 0..2048 {
        rec.response_chunk("byok_server", Bytes::from_static(b"x"));
    }
    service.recorder("busy").finish(None);
    tokio::time::timeout(Duration::from_secs(8), async {
        loop {
            if store
                .cursor_trace("busy")
                .await
                .unwrap()
                .is_some_and(|t| t.status == "completed")
            {
                break;
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    })
    .await
    .unwrap();
    tasks.shutdown(Duration::from_secs(2)).await;
}
