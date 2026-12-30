//! Verifies the storage quota, the TTL pass, and the cleanup audit trail.
#[path = "support/fixtures.rs"]
mod fixtures;

use crbyok_server::storage::{QuotaLevel, StorageQuota, StorageRetention, Store};

const GIB: i64 = 1024 * 1024 * 1024;
const DAY_MS: i64 = 24 * 60 * 60 * 1000;

fn now_ms() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_millis() as i64
}

#[tokio::test]
async fn a_fresh_install_enforces_the_suggested_limit() {
    let (_directory, store) = fixtures::temp_store().await;

    let status = store.quota_status().await.unwrap();

    assert!(
        status.configured_limit_bytes.is_none(),
        "nothing has been confirmed yet"
    );
    assert!(status.suggested_limit_bytes > 0);
    assert_eq!(
        status.limit_bytes, status.suggested_limit_bytes,
        "the suggestion is enforced before the user confirms one"
    );
    assert!(status.enabled);
    assert_eq!(status.level, QuotaLevel::Normal);
    assert_eq!(
        status.used_bytes,
        status.database_bytes + status.object_bytes
    );
    assert!(status.free_bytes.is_some());
}

#[tokio::test]
async fn a_confirmed_limit_replaces_the_suggestion_and_survives_a_reopen() {
    let (directory, store) = fixtures::temp_store().await;
    let limit = 3 * GIB;

    let saved = store
        .set_storage_quota(StorageQuota {
            limit_bytes: Some(limit),
        })
        .await
        .unwrap();
    assert_eq!(saved.limit_bytes, Some(limit));

    let status = store.quota_status().await.unwrap();
    assert_eq!(status.configured_limit_bytes, Some(limit));
    assert_eq!(status.limit_bytes, limit);

    // The setting lives in the config database, so it must be there after a
    // reopen of the same paths.
    let reopened = Store::connect(&format!(
        "sqlite://{}",
        directory.path().join("test.db").display()
    ))
    .await
    .unwrap();
    assert_eq!(
        reopened.storage_quota().await.unwrap().limit_bytes,
        Some(limit)
    );
}

#[tokio::test]
async fn a_limit_too_small_to_hold_a_runtime_is_rejected() {
    let (_directory, store) = fixtures::temp_store().await;

    let error = store
        .set_storage_quota(StorageQuota {
            limit_bytes: Some(1024),
        })
        .await
        .expect_err("a 1 KiB quota cannot hold a database");

    assert!(error.to_string().contains("at least"));
    assert_eq!(
        store.storage_quota().await.unwrap(),
        StorageQuota::default(),
        "a rejected limit must not be stored"
    );
}

#[tokio::test]
async fn an_unconfirmed_limit_can_be_cleared_back_to_the_suggestion() {
    let (_directory, store) = fixtures::temp_store().await;

    store
        .set_storage_quota(StorageQuota {
            limit_bytes: Some(4 * GIB),
        })
        .await
        .unwrap();
    store
        .set_storage_quota(StorageQuota { limit_bytes: None })
        .await
        .unwrap();

    let status = store.quota_status().await.unwrap();
    assert!(status.configured_limit_bytes.is_none());
    assert_eq!(status.limit_bytes, status.suggested_limit_bytes);
}

#[tokio::test]
async fn the_pass_expires_trace_and_call_summaries_with_their_payloads() {
    let (_directory, store) = fixtures::temp_store().await;
    let now = now_ms();
    let expired = register_trace(&store, "old-request", now - 40 * DAY_MS).await;
    let fresh = register_trace(&store, "fresh-request", now).await;
    sqlx::query(
        "INSERT INTO llm_calls(
            call_id, run_id, conversation_id, provider_call_index,
            provider_type, provider_url, request_type, request_url,
            model_id, display_name, status,
            created_at_ms, message_count, tool_count, detailed
         ) VALUES (
            'old-call', 'run', 'conversation', 0,
            'openai-chat', 'https://example.com/v1',
            'openai-chat', 'https://example.com/v1/chat/completions',
            'model', 'Model', 'completed', ?, 1, 0, 0
         )",
    )
    .bind(now - 400 * DAY_MS)
    .execute(store.pool())
    .await
    .unwrap();

    let report = store.retention_pass(now).await.unwrap();

    assert_eq!(report.removed_trace_summaries, 1);
    assert_eq!(report.removed_call_summaries, 1);
    let traces: Vec<String> =
        sqlx::query_scalar("SELECT request_id FROM cursor_run_traces ORDER BY request_id")
            .fetch_all(store.pool())
            .await
            .unwrap();
    assert_eq!(traces, ["fresh-request"]);
    let artifacts: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM cursor_run_trace_artifacts")
        .fetch_one(store.pool())
        .await
        .unwrap();
    assert_eq!(artifacts, 1, "the surviving trace keeps its artifact");
    assert!(
        store.get_blob(&expired[0]).await.unwrap().is_none(),
        "the expired trace payload must be reclaimed"
    );
    assert!(
        store.get_blob(&fresh[0]).await.unwrap().is_some(),
        "the surviving trace keeps its payload"
    );
    let calls: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM llm_calls")
        .fetch_one(store.pool())
        .await
        .unwrap();
    assert_eq!(calls, 0);

    let events: i64 = sqlx::query_scalar(
        "SELECT COUNT(*) FROM storage_events WHERE action = 'retention_pass' AND trigger = 'automatic'",
    )
    .fetch_one(store.pool())
    .await
    .unwrap();
    assert_eq!(events, 1, "the pass must leave one audit row");
}

#[tokio::test]
async fn a_pass_that_removes_nothing_writes_no_audit_row() {
    let (_directory, store) = fixtures::temp_store().await;

    let report = store.retention_pass(now_ms()).await.unwrap();

    assert!(report.is_empty());
    let events: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM storage_events")
        .fetch_one(store.pool())
        .await
        .unwrap();
    assert_eq!(events, 0);
}

#[tokio::test]
async fn conversation_retention_and_the_object_pass_are_independent() {
    let (_directory, store) = fixtures::temp_store().await;
    // Retention disabled: the object sweep must still run.
    store
        .set_storage_retention(StorageRetention {
            enabled: false,
            retention_days: 90,
            explicitly_confirmed: false,
        })
        .await
        .unwrap();
    let object = store.put_blob(b"orphan cache").await.unwrap();
    sqlx::query("UPDATE cas_objects SET created_at_ms = ? WHERE digest = ?")
        .bind(now_ms() - 30 * DAY_MS)
        .bind(object.as_bytes().as_slice())
        .execute(store.pool())
        .await
        .unwrap();

    store.retention_pass(now_ms()).await.unwrap();

    assert!(store.get_blob(&object).await.unwrap().is_none());
}

/// Inserts a trace summary and one artifact row linked to `payload`.
async fn register_trace(store: &Store, request_id: &str, received_at_ms: i64) -> Vec<BlobId> {
    sqlx::query(
        "INSERT INTO cursor_run_traces(request_id, route, status, received_at_ms)
         VALUES (?, 'local_byok', 'completed', ?)",
    )
    .bind(request_id)
    .bind(received_at_ms)
    .execute(store.pool())
    .await
    .unwrap();
    let payload = store.put_blob(request_id.as_bytes()).await.unwrap();
    sqlx::query(
        "INSERT INTO cursor_run_trace_artifacts(
            request_id, seq, artifact_type, source, digest, metadata_json, created_at_ms
         ) VALUES (?, 0, 'checkpoint', 'byok_server', ?, '{}', ?)",
    )
    .bind(request_id)
    .bind(payload.as_bytes().as_slice())
    .bind(received_at_ms)
    .execute(store.pool())
    .await
    .unwrap();
    vec![payload]
}

use crbyok_server::storage::BlobId;

#[tokio::test]
async fn pressure_shrinks_the_file_oldest_first_without_touching_active_calls_or_summaries() {
    let (_directory, store) = fixtures::temp_store().await;
    let now = now_ms();
    let limit = 64 * 1024 * 1024;
    store
        .set_storage_quota(StorageQuota {
            limit_bytes: Some(limit),
        })
        .await
        .unwrap();
    for (id, age, mib) in [
        ("running", 3000, 8),
        ("old", 2000, 16),
        ("recent", 1000, 48),
    ] {
        sqlx::query(
            "INSERT INTO llm_calls(
            call_id, run_id, conversation_id, provider_call_index, provider_type,
            provider_url, request_type, request_url, model_id, display_name, status,
            created_at_ms, finished_at_ms, message_count, tool_count, detailed
        ) VALUES (?, 'run','thread',0,'chat','url','chat','url','model','Model',?, ?, ?, 1,0,1)",
        )
        .bind(id)
        .bind(if id == "running" {
            "running"
        } else {
            "completed"
        })
        .bind(now - age)
        .bind((id != "running").then_some(now - 1))
        .execute(store.pool())
        .await
        .unwrap();
        sqlx::query("INSERT INTO llm_call_requests VALUES (?, '{}','{}',4)")
            .bind(id)
            .execute(store.pool())
            .await
            .unwrap();
        sqlx::query("INSERT INTO llm_call_response_chunks VALUES (?,1,0,zeroblob(?2),?2)")
            .bind(id)
            .bind(mib * 1024 * 1024)
            .execute(store.pool())
            .await
            .unwrap();
    }
    assert!(store.quota_status().await.unwrap().used_bytes > limit);
    let report = store.retention_pass(now).await.unwrap();
    assert_eq!(report.removed_call_details, 1);
    assert_eq!(report.removed_call_detail_bytes, 16 * 1024 * 1024 + 4);
    let after = store.quota_status().await.unwrap();
    assert!(after.used_bytes < limit, "{after:?}");
    assert_eq!(store.statistics_storage().await.unwrap().call_count, 3);
    for table in ["llm_call_requests", "llm_call_response_chunks"] {
        let ids: Vec<String> =
            sqlx::query_scalar(&format!("SELECT call_id FROM {table} ORDER BY call_id"))
                .fetch_all(store.pool())
                .await
                .unwrap();
        assert_eq!(ids, ["recent", "running"]);
    }
    assert_eq!(
        store
            .retention_pass(now)
            .await
            .unwrap()
            .removed_call_details,
        0
    );
}

#[tokio::test]
async fn protected_usage_suspends_new_diagnostics_without_changing_the_setting() {
    let (_directory, store) = fixtures::temp_store().await;
    store.set_detailed_logging(true).await.unwrap();
    store
        .set_storage_quota(StorageQuota {
            limit_bytes: Some(64 * 1024 * 1024),
        })
        .await
        .unwrap();
    // A non-disposable allocation, like conversation history, must survive.
    sqlx::query("CREATE TABLE protected_fixture (payload BLOB)")
        .execute(store.pool())
        .await
        .unwrap();
    sqlx::query("INSERT INTO protected_fixture VALUES (zeroblob(68157440))")
        .execute(store.pool())
        .await
        .unwrap();
    store.retention_pass(now_ms()).await.unwrap();
    assert!(store.detailed_logging().await.unwrap());
    assert!(!store
        .start_cursor_trace_if_detailed("blocked", None, "route", None, None)
        .await
        .unwrap());
    assert_eq!(
        sqlx::query_scalar::<_, i64>("SELECT length(payload) FROM protected_fixture")
            .fetch_one(store.pool())
            .await
            .unwrap(),
        68157440
    );
    store
        .set_storage_quota(StorageQuota {
            limit_bytes: Some(GIB),
        })
        .await
        .unwrap();
    store.retention_pass(now_ms()).await.unwrap();
    assert!(store
        .start_cursor_trace_if_detailed("allowed", None, "route", None, None)
        .await
        .unwrap());
}
