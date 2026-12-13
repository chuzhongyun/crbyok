//! Verifies Conversation storage cleanup and the guards that protect live history.
#[path = "support/fixtures.rs"]
mod fixtures;

use crbyok_server::{
    model::{
        CanonicalMessage, ContentPart, ConversationId, MessageContent, Origin, Role,
        ToolImageReference, ToolResultContent,
    },
    storage::{BlobId, PruneDisposition, PruneMode, StorageRetention, Store, TableUsageReport},
};

/// Epoch milliseconds, matching the store's clock.
fn now_ms() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_millis() as i64
}

const DAY_MS: i64 = 24 * 60 * 60 * 1000;

/// Seeds `messages` as the current checkpoint and backdates `updated_at_ms`.
async fn seed(store: &Store, conversation_id: &str, messages: &[CanonicalMessage], age_ms: i64) {
    let conversation = ConversationId::new(conversation_id.to_owned());
    let checkpoint = store
        .import_checkpoint(&conversation, messages)
        .await
        .unwrap();
    sqlx::query(
        "UPDATE conversations SET current_checkpoint_id = ?, updated_at_ms = ?
         WHERE conversation_id = ?",
    )
    .bind(checkpoint.0)
    .bind(now_ms() - age_ms)
    .bind(conversation_id)
    .execute(store.pool())
    .await
    .unwrap();
}

fn image_message(call_id: &str, blob: &BlobId) -> CanonicalMessage {
    CanonicalMessage {
        message_id: format!("{call_id}:result"),
        role: Role::Tool,
        origin: Origin::Tool,
        content: MessageContent::ToolResult(ToolResultContent {
            call_id: call_id.to_owned(),
            name: "Read".into(),
            content: "Read image file: shot.png".into(),
            is_error: false,
            image: Some(ToolImageReference {
                blob_id: blob.to_base64(),
                mime_type: "image/png".into(),
                path: "shot.png".into(),
            }),
            provider_parts: Vec::new(),
        }),
        runtime_event_id: None,
    }
}

async fn count(store: &Store, table: &str, conversation_id: &str) -> i64 {
    sqlx::query_scalar(&format!(
        "SELECT COUNT(*) FROM {table} WHERE conversation_id = ?"
    ))
    .bind(conversation_id)
    .fetch_one(store.pool())
    .await
    .unwrap()
}

async fn dispositions(
    store: &Store,
    ids: &[String],
    cutoff_ms: Option<i64>,
    mode: PruneMode,
) -> Vec<PruneDisposition> {
    store
        .prune_conversations(ids, cutoff_ms, mode)
        .await
        .unwrap()
        .into_iter()
        .map(|outcome| outcome.disposition)
        .collect()
}

#[tokio::test]
async fn active_run_blocks_cleanup() {
    let (_directory, store) = fixtures::temp_store().await;
    seed(
        &store,
        "conv",
        &[fixtures::user("u1", "hello")],
        200 * DAY_MS,
    )
    .await;
    sqlx::query(
        "INSERT INTO conversation_leases
         (conversation_id, run_id, owner_id, heartbeat_at_ms, expires_at_ms)
         VALUES ('conv', 'run-1', 'test', 0, 0)",
    )
    .execute(store.pool())
    .await
    .unwrap();

    let result = dispositions(&store, &["conv".into()], None, PruneMode::Delete).await;

    assert_eq!(result, vec![PruneDisposition::SkippedActiveRun]);
    assert_eq!(count(&store, "messages", "conv").await, 1);
}

#[tokio::test]
async fn recent_conversation_blocks_age_based_cleanup() {
    let (_directory, store) = fixtures::temp_store().await;
    seed(&store, "conv", &[fixtures::user("u1", "hello")], 0).await;

    let cutoff = now_ms() - 90 * DAY_MS;
    let result = dispositions(&store, &["conv".into()], Some(cutoff), PruneMode::Delete).await;

    assert_eq!(result, vec![PruneDisposition::SkippedNotExpired]);
    assert_eq!(count(&store, "messages", "conv").await, 1);
}

#[tokio::test]
async fn pending_tool_round_blocks_cleanup() {
    let (_directory, store) = fixtures::temp_store().await;
    seed(
        &store,
        "conv",
        &[fixtures::user("u1", "hello")],
        200 * DAY_MS,
    )
    .await;
    let checkpoint: i64 = sqlx::query_scalar(
        "SELECT current_checkpoint_id FROM conversations WHERE conversation_id = 'conv'",
    )
    .fetch_one(store.pool())
    .await
    .unwrap();
    sqlx::query(
        "INSERT INTO runs(run_id, conversation_id, base_checkpoint_id, head_checkpoint_id,
            run_kind, status, created_at_ms, updated_at_ms)
         VALUES ('run-1', 'conv', ?, ?, 'root', 'running', 0, 0)",
    )
    .bind(checkpoint)
    .bind(checkpoint)
    .execute(store.pool())
    .await
    .unwrap();
    sqlx::query(
        "INSERT INTO tool_rounds(round_id, run_id, base_checkpoint_id, assistant_json,
            status, created_at_ms, updated_at_ms)
         VALUES ('round-1', 'run-1', ?, '{}', 'pending', 0, 0)",
    )
    .bind(checkpoint)
    .execute(store.pool())
    .await
    .unwrap();

    let result = dispositions(&store, &["conv".into()], None, PruneMode::Delete).await;

    assert_eq!(result, vec![PruneDisposition::SkippedPendingToolRound]);
}

#[tokio::test]
async fn deleting_a_conversation_removes_all_owned_rows() {
    let (_directory, store) = fixtures::temp_store().await;
    seed(
        &store,
        "conv",
        &[fixtures::user("u1", "hello"), fixtures::user("u2", "again")],
        200 * DAY_MS,
    )
    .await;

    let outcome = store
        .prune_conversations(&["conv".into()], None, PruneMode::Delete)
        .await
        .unwrap()
        .remove(0);

    assert_eq!(outcome.disposition, PruneDisposition::Deleted);
    assert_eq!(outcome.removed_messages, 2);
    for table in ["messages", "conversation_checkpoints", "conversations"] {
        assert_eq!(
            count(&store, table, "conv").await,
            0,
            "{table} must be empty"
        );
    }
    let checkpoints: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM checkpoint_messages")
        .fetch_one(store.pool())
        .await
        .unwrap();
    assert_eq!(checkpoints, 0);
}

#[tokio::test]
async fn objects_shared_with_a_live_conversation_are_kept() {
    let (_directory, store) = fixtures::temp_store().await;
    let blob = store.put_blob(b"image-bytes").await.unwrap();

    seed(
        &store,
        "old",
        &[
            fixtures::user("u1", "hello"),
            image_message("call-1", &blob),
        ],
        200 * DAY_MS,
    )
    .await;
    seed(
        &store,
        "fresh",
        &[
            fixtures::user("u2", "hello"),
            image_message("call-2", &blob),
        ],
        0,
    )
    .await;

    store
        .prune_conversations(&["old".into()], None, PruneMode::Delete)
        .await
        .unwrap();

    assert!(
        store.get_blob(&blob).await.unwrap().is_some(),
        "an object still referenced by another conversation must survive"
    );

    store
        .prune_conversations(&["fresh".into()], None, PruneMode::Delete)
        .await
        .unwrap();

    assert!(
        store.get_blob(&blob).await.unwrap().is_none(),
        "the object must be reclaimed once nothing references it"
    );
}

#[tokio::test]
async fn truncation_keeps_the_recent_tail_and_a_marker() {
    let (_directory, store) = fixtures::temp_store().await;
    let messages = (0..30)
        .map(|index| fixtures::user(&format!("u{index}"), &format!("message {index}")))
        .collect::<Vec<_>>();
    seed(&store, "conv", &messages, 200 * DAY_MS).await;

    let outcome = store
        .prune_conversations(&["conv".into()], None, PruneMode::Truncate)
        .await
        .unwrap()
        .remove(0);

    assert_eq!(outcome.disposition, PruneDisposition::Truncated);
    let remaining = store
        .load_current_messages(&ConversationId::new("conv"))
        .await
        .unwrap();
    assert_eq!(remaining.len(), 21, "20 recent messages plus the marker");
    let MessageContent::Parts { parts } = &remaining[0].content else {
        panic!("the marker must be textual");
    };
    let ContentPart::Text { text } = &parts[0] else {
        panic!("the marker must be text");
    };
    assert!(
        text.contains("10 earlier messages removed"),
        "unexpected marker: {text}"
    );
    assert_eq!(remaining[1].message_id, "u10");
    assert_eq!(remaining[20].message_id, "u29");
}

#[tokio::test]
async fn truncation_is_idempotent() {
    let (_directory, store) = fixtures::temp_store().await;
    let messages = (0..30)
        .map(|index| fixtures::user(&format!("u{index}"), &format!("message {index}")))
        .collect::<Vec<_>>();
    seed(&store, "conv", &messages, 200 * DAY_MS).await;

    for _ in 0..3 {
        store
            .prune_conversations(&["conv".into()], None, PruneMode::Truncate)
            .await
            .unwrap();
    }

    let remaining = store
        .load_current_messages(&ConversationId::new("conv"))
        .await
        .unwrap();
    assert_eq!(
        remaining.len(),
        21,
        "repeated truncation must not duplicate"
    );
    let markers = remaining
        .iter()
        .filter(|message| message.message_id.starts_with("runtime:truncated:"))
        .count();
    assert_eq!(markers, 1);
}

#[tokio::test]
async fn storage_report_counts_free_pages_and_files() {
    let (_directory, store) = fixtures::temp_store().await;
    seed(&store, "conv", &[fixtures::user("u1", "hello")], 0).await;

    let report = store.storage_report().await.unwrap();

    assert!(report.page_size > 0);
    assert!(report.page_count > 0);
    assert!(report.file_bytes > 0);
    assert!(report.database_bytes > 0);
    assert!(report.freelist_count >= 0);
}

/// The per-table walk is opt-in and must stay off the cheap report path: a
/// multi-gigabyte database takes minutes in `dbstat`, so the report cannot carry
/// it or the storage screen never finishes loading.
#[tokio::test]
async fn table_usage_is_separate_from_the_report() {
    let (_directory, store) = fixtures::temp_store().await;
    seed(&store, "conv", &[fixtures::user("u1", "hello")], 0).await;

    let report = store.storage_report().await.unwrap();
    assert!(report.page_count > 0);

    match store.table_usage().await.unwrap() {
        TableUsageReport::Ready { tables } => {
            assert!(
                tables.iter().any(|table| table.name == "messages"),
                "the breakdown must list real tables: {tables:?}"
            );
        }
        // A tiny temporary database is far below the budget, so any other
        // outcome means the guard is misconfigured.
        other => panic!("expected a ready breakdown, got {other:?}"),
    }
}

#[tokio::test]
async fn conversation_sizes_report_each_payload_total() {
    let (_directory, store) = fixtures::temp_store().await;
    seed(&store, "small", &[fixtures::user("u1", "hello")], 0).await;
    let large_text = "x".repeat(4096);
    seed(&store, "large", &[fixtures::user("u2", &large_text)], 0).await;

    let usage = store.conversation_usage(10).await.unwrap();
    assert_eq!(usage.len(), 2);
    assert!(usage.iter().all(|item| item.message_count == 1));
    assert!(usage.iter().all(|item| item.active_run_id.is_none()));

    let ids = vec!["small".to_owned(), "missing".to_owned(), "large".to_owned()];
    let sizes = store.conversation_sizes(&ids).await.unwrap();
    assert_eq!(
        sizes
            .iter()
            .map(|item| item.conversation_id.as_str())
            .collect::<Vec<_>>(),
        ["small", "missing", "large"]
    );
    assert!(sizes[0].bytes > 0);
    assert_eq!(sizes[1].bytes, 0);
    assert!(sizes[2].bytes > sizes[0].bytes);
    assert_eq!(
        store.conversation_bytes(&ids).await.unwrap(),
        sizes.iter().map(|item| item.bytes).sum::<i64>()
    );
}

#[tokio::test]
async fn retention_setting_bounds_the_cutoff() {
    let (_directory, store) = fixtures::temp_store().await;

    let default = store.storage_retention().await.unwrap();
    assert_eq!(default, StorageRetention::default());
    assert_eq!(default.retention_days, 90);
    assert!(!default.enabled, "auto cleanup is opt-in");

    let now = now_ms();
    assert_eq!(default.cutoff_ms(now), None);

    let enabled = StorageRetention {
        enabled: true,
        explicitly_confirmed: true,
        ..default
    };
    assert_eq!(enabled.cutoff_ms(now), Some(now - 90 * DAY_MS));

    let disabled = StorageRetention {
        enabled: false,
        retention_days: 90,
        explicitly_confirmed: false,
    };
    assert_eq!(disabled.cutoff_ms(now), None, "disabled keeps everything");

    let saved = store
        .set_storage_retention(StorageRetention {
            enabled: true,
            retention_days: 7,
            explicitly_confirmed: true,
        })
        .await
        .unwrap();
    assert_eq!(saved.retention_days, 7);
    assert_eq!(store.storage_retention().await.unwrap().retention_days, 7);
}

#[tokio::test]
async fn maintenance_sweeps_unreferenced_objects_past_their_ttl() {
    let (_directory, store) = fixtures::temp_store().await;
    let image_blob = store.put_blob(b"read-image-bytes").await.unwrap();
    let trace_blob = store.put_blob(b"trace-artifact-bytes").await.unwrap();
    let old_proto_blob = store.put_blob(b"old-protocol-cache").await.unwrap();
    let fresh_proto_blob = store.put_blob(b"fresh-protocol-cache").await.unwrap();

    seed(
        &store,
        "conv",
        &[
            fixtures::user("u1", "hello"),
            image_message("call-1", &image_blob),
        ],
        30 * DAY_MS,
    )
    .await;

    sqlx::query(
        "INSERT INTO cursor_run_traces(request_id, route, status, received_at_ms)
         VALUES ('req-1', 'local_byok', 'completed', 0)",
    )
    .execute(store.pool())
    .await
    .unwrap();
    sqlx::query(
        "INSERT INTO cursor_run_trace_artifacts(
            request_id, seq, artifact_type, source, digest, metadata_json, created_at_ms
         ) VALUES ('req-1', 0, 'checkpoint', 'byok_server', ?, '{}', 0)",
    )
    .bind(trace_blob.as_bytes().as_slice())
    .execute(store.pool())
    .await
    .unwrap();

    let now = now_ms();
    for blob in [&image_blob, &trace_blob, &old_proto_blob] {
        sqlx::query("UPDATE cas_objects SET created_at_ms = ? WHERE digest = ?")
            .bind(now - 30 * DAY_MS)
            .bind(blob.as_bytes().as_slice())
            .execute(store.pool())
            .await
            .unwrap();
    }
    sqlx::query("UPDATE cas_objects SET created_at_ms = ? WHERE digest = ?")
        .bind(now - 60 * 60 * 1000)
        .bind(fresh_proto_blob.as_bytes().as_slice())
        .execute(store.pool())
        .await
        .unwrap();

    let status = store.maintain(true).await.unwrap();
    assert_eq!(status.objects.removed_objects, 1);
    assert!(store.get_blob(&old_proto_blob).await.unwrap().is_none());
    assert!(store.get_blob(&fresh_proto_blob).await.unwrap().is_some());
    // Referenced payloads are never swept, whatever their age.
    assert!(store.get_blob(&image_blob).await.unwrap().is_some());
    assert!(store.get_blob(&trace_blob).await.unwrap().is_some());

    let second = store.maintain(false).await.unwrap();
    assert_eq!(second.objects.removed_objects, 0);
}

#[tokio::test]
async fn rewriting_a_cache_object_refreshes_its_ttl() {
    let (_directory, store) = fixtures::temp_store().await;
    let blob = store.put_blob(b"reused-root-message").await.unwrap();
    sqlx::query("UPDATE cas_objects SET created_at_ms = ? WHERE digest = ?")
        .bind(now_ms() - 30 * DAY_MS)
        .bind(blob.as_bytes().as_slice())
        .execute(store.pool())
        .await
        .unwrap();

    let refreshed = store.put_blob(b"reused-root-message").await.unwrap();
    assert_eq!(refreshed, blob);

    let status = store.maintain(false).await.unwrap();
    assert_eq!(status.objects.removed_objects, 0);
    assert!(store.get_blob(&blob).await.unwrap().is_some());
}
