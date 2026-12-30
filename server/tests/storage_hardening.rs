//! Stage 7 storage hardening, integrity, fault, and security boundary tests.
#[path = "support/fixtures.rs"]
mod fixtures;

use std::{io::Write, sync::Arc};

use crbyok_server::{
    cursor::protocol::{connect, json_stream},
    model::ConversationId,
    secrets::MemoryVault,
    storage::{validate_archive_entry_path, Store},
};
use zip::{write::SimpleFileOptions, ZipWriter};

#[tokio::test]
async fn sqlite_pragmas_application_ids_and_permissions_are_enforced() {
    let directory = tempfile::tempdir().unwrap();
    let config_db = directory.path().join("config.db");
    let runtime_db = directory.path().join("runtime.db");
    let store = Store::connect_databases_with_vault(
        &format!("sqlite://{}", config_db.display()),
        &format!("sqlite://{}", runtime_db.display()),
        Arc::new(MemoryVault::default()),
    )
    .await
    .unwrap();

    let runtime_trusted: i64 = sqlx::query_scalar("PRAGMA trusted_schema")
        .fetch_one(store.pool())
        .await
        .unwrap();
    assert_eq!(runtime_trusted, 0, "runtime DB must disable trusted_schema");

    let runtime_app_id: i64 = sqlx::query_scalar("PRAGMA application_id")
        .fetch_one(store.pool())
        .await
        .unwrap();
    assert_eq!(runtime_app_id, 0x4342_4B52);

    let config_trusted: i64 = sqlx::query_scalar("PRAGMA trusted_schema")
        .fetch_one(store.configuration_pool())
        .await
        .unwrap();
    assert_eq!(config_trusted, 0, "config DB must disable trusted_schema");

    let config_app_id: i64 = sqlx::query_scalar("PRAGMA application_id")
        .fetch_one(store.configuration_pool())
        .await
        .unwrap();
    assert_eq!(config_app_id, 0x4342_4B43);

    store.verify_integrity().await.unwrap();

    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        for db in [&config_db, &runtime_db] {
            let mode = std::fs::metadata(db).unwrap().permissions().mode() & 0o777;
            assert_eq!(mode, 0o600, "DB {} should be owner-only 0600", db.display());
        }
    }
}

#[tokio::test]
async fn emergency_reserve_exists_and_releases_once() {
    let (_directory, store) = fixtures::temp_store().await;
    assert!(store.has_emergency_reserve());
    let freed = store.release_emergency_reserve().unwrap();
    assert!(freed >= 1024 * 1024);
    assert!(!store.has_emergency_reserve());
    assert_eq!(store.release_emergency_reserve().unwrap(), 0);
}

#[tokio::test]
async fn corrupt_runtime_db_fails_closed_on_startup() {
    let directory = tempfile::tempdir().unwrap();
    let config_db = directory.path().join("config.db");
    let runtime_db = directory.path().join("runtime.db");
    std::fs::write(&runtime_db, b"definitely-not-a-valid-sqlite-database").unwrap();

    let result = Store::connect_databases_with_vault(
        &format!("sqlite://{}", config_db.display()),
        &format!("sqlite://{}", runtime_db.display()),
        Arc::new(MemoryVault::default()),
    )
    .await;
    assert!(result.is_err(), "corrupt runtime.db must fail closed");
}

#[tokio::test]
async fn portable_archive_import_rejects_tampered_checksum_and_path_traversal() {
    let (_directory, store) = fixtures::temp_store().await;

    // 1. Tampered manifest checksum must be rejected.
    let mut buf = Vec::new();
    {
        let mut zip = ZipWriter::new(std::io::Cursor::new(&mut buf));
        let opts = SimpleFileOptions::default();
        zip.start_file("config.jsonl", opts).unwrap();
        zip.write_all(b"").unwrap();
        zip.start_file("conversations.jsonl", opts).unwrap();
        zip.write_all(b"").unwrap();
        zip.start_file("messages.jsonl", opts).unwrap();
        zip.write_all(b"").unwrap();
        zip.start_file("manifest.json", opts).unwrap();
        zip.write_all(
            br#"{
                "format_version": 2,
                "schema_version": 2,
                "exported_at_ms": 1,
                "archive_sha256": "0000000000000000000000000000000000000000000000000000000000000000",
                "files": [
                    { "path": "config.jsonl", "sha256": "deadbeef", "bytes": 0 }
                ]
            }"#,
        )
        .unwrap();
        zip.finish().unwrap();
    }
    let tampered = store.import_portable_archive(&buf, false).await;
    assert!(tampered.is_err(), "tampered checksum must fail");

    // 2. Zip-slip entry path must be rejected before reading.
    let mut slip = Vec::new();
    {
        let mut zip = ZipWriter::new(std::io::Cursor::new(&mut slip));
        let opts = SimpleFileOptions::default();
        zip.start_file("../escape.txt", opts).unwrap();
        zip.write_all(b"evil").unwrap();
        zip.finish().unwrap();
    }
    let traversal = store.import_portable_archive(&slip, false).await;
    assert!(traversal.is_err(), "path traversal entry must fail");
}

#[test]
fn property_archive_entry_path_validator_blocks_unsafe_paths() {
    for safe in [
        "manifest.json",
        "config.jsonl",
        "conversations.jsonl",
        "messages.jsonl",
        "attachments/0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef",
    ] {
        assert!(
            validate_archive_entry_path(safe).is_ok(),
            "should allow {safe}"
        );
    }
    for unsafe_path in [
        "",
        "/etc/passwd",
        "../manifest.json",
        "attachments/../../evil",
        "attachments\\evil",
        "C:/Windows/System32",
        "attachments/./foo",
        "manifest.json\0.txt",
    ] {
        assert!(
            validate_archive_entry_path(unsafe_path).is_err(),
            "should reject {unsafe_path:?}"
        );
    }
}

#[test]
fn property_connect_frames_decode_round_trip_and_reject_truncation() {
    let mut seed: u64 = 0x5EED_CAFE_1234_5678;
    let mut next_u8 = || -> u8 {
        seed = seed.wrapping_mul(6364136223846793005).wrapping_add(1);
        (seed >> 33) as u8
    };

    let mut wire = Vec::new();
    let mut expected = Vec::new();
    for size in [0usize, 1, 7, 64, 513, 2048] {
        let payload: Vec<u8> = (0..size).map(|_| next_u8()).collect();
        let flags = if size == 2048 {
            connect::END_STREAM_FLAG
        } else {
            0
        };
        wire.push(flags);
        wire.extend_from_slice(&(payload.len() as u32).to_be_bytes());
        wire.extend_from_slice(&payload);
        expected.push((flags, payload));
    }

    let decoded = connect::decode_frames(&wire).unwrap();
    assert_eq!(decoded.len(), expected.len());
    for ((got_flags, got_payload), (exp_flags, exp_payload)) in decoded.iter().zip(expected.iter())
    {
        assert_eq!(*got_flags, *exp_flags);
        assert_eq!(got_payload.as_ref(), exp_payload.as_slice());
    }

    // Truncating any trailing byte from a non-empty frame must fail cleanly without panicking.
    for cut in 1..16 {
        let truncated = &wire[..wire.len() - cut];
        assert!(connect::decode_frames(truncated).is_err());
    }
}

#[tokio::test]
async fn fault_injection_sqlite_full_rolls_back_and_recovers_after_reserve_release() {
    let directory = tempfile::tempdir().unwrap();
    let config_db = directory.path().join("config.db");
    let runtime_db = directory.path().join("runtime.db");
    let store = Store::connect_databases_with_vault(
        &format!("sqlite://{}", config_db.display()),
        &format!("sqlite://{}", runtime_db.display()),
        Arc::new(MemoryVault::default()),
    )
    .await
    .unwrap();

    let keep_id = ConversationId::new("conv-keep");
    let cp = store
        .import_checkpoint(
            &keep_id,
            &[fixtures::user("m-keep", "must survive full disk")],
        )
        .await
        .unwrap();
    sqlx::query("UPDATE conversations SET current_checkpoint_id = ? WHERE conversation_id = ?")
        .bind(cp.0)
        .bind("conv-keep")
        .execute(store.pool())
        .await
        .unwrap();

    // Force SQLITE_FULL (ENOSPC equivalent inside SQLite) via max_page_count on a single connection.
    let mut conn = store.pool().acquire().await.unwrap();
    let current_pages: i64 = sqlx::query_scalar("PRAGMA page_count")
        .fetch_one(&mut *conn)
        .await
        .unwrap();
    sqlx::query(&format!("PRAGMA max_page_count = {}", current_pages + 1))
        .execute(&mut *conn)
        .await
        .unwrap();
    let giant = "x".repeat(256 * 1024);
    let write_result = sqlx::query(
        "INSERT INTO messages (conversation_id, message_id, role, origin, payload_json, created_at_ms)
         VALUES ('conv-keep', 'm-overflow', 'user', 'user', ?, 1)",
    )
    .bind(&giant)
    .execute(&mut *conn)
    .await;
    assert!(
        write_result.is_err(),
        "oversized write under max_page_count cap must fail with SQLITE_FULL"
    );

    // Lift page cap and release emergency reserve as recovery step.
    sqlx::query("PRAGMA max_page_count = 1073741823")
        .execute(&mut *conn)
        .await
        .unwrap();
    drop(conn);

    let freed = store.release_emergency_reserve().unwrap();
    assert!(freed >= 1024 * 1024);

    let report = store.verify_integrity().await.unwrap();
    assert!(report.config_ok && report.runtime_ok && report.foreign_key_violations == 0);
    let kept = store.message(&keep_id, "m-keep").await.unwrap();
    assert!(
        kept.is_some(),
        "existing committed message must remain intact"
    );
}

#[cfg(unix)]
#[tokio::test]
async fn fault_injection_readonly_database_fails_writes_safely() {
    use std::os::unix::fs::PermissionsExt;

    let directory = tempfile::tempdir().unwrap();
    let config_db = directory.path().join("config.db");
    let runtime_db = directory.path().join("runtime.db");
    let store = Store::connect_databases_with_vault(
        &format!("sqlite://{}", config_db.display()),
        &format!("sqlite://{}", runtime_db.display()),
        Arc::new(MemoryVault::default()),
    )
    .await
    .unwrap();

    let conv = ConversationId::new("conv-ro");
    store
        .import_checkpoint(
            &conv,
            &[fixtures::user("m-ro", "persisted before readonly")],
        )
        .await
        .unwrap();
    drop(store);

    // Restrict database files to read-only.
    let mut restricted = Vec::new();
    for suffix in ["", "-wal", "-shm"] {
        let p = directory.path().join(format!("runtime.db{suffix}"));
        if p.exists() {
            std::fs::set_permissions(&p, std::fs::Permissions::from_mode(0o400)).unwrap();
            restricted.push(p);
        }
    }

    // Attempting a write via a read-only SQLite connection fails cleanly without corrupting data.
    let ro_pool = sqlx::sqlite::SqlitePoolOptions::new()
        .max_connections(1)
        .connect_with(
            sqlx::sqlite::SqliteConnectOptions::new()
                .filename(&runtime_db)
                .read_only(true),
        )
        .await
        .unwrap();
    let ro_write = sqlx::query(
        "INSERT INTO storage_events (created_at_ms, trigger_kind, action, summary_json)
         VALUES (1, 'test', 'ro', '{}')",
    )
    .execute(&ro_pool)
    .await;
    assert!(
        ro_write.is_err(),
        "write against read-only DB must fail cleanly"
    );
    ro_pool.close().await;

    // Restore permissions and verify zero corruption.
    for p in restricted {
        std::fs::set_permissions(&p, std::fs::Permissions::from_mode(0o600)).unwrap();
    }
    let reopened = Store::connect_databases_with_vault(
        &format!("sqlite://{}", config_db.display()),
        &format!("sqlite://{}", runtime_db.display()),
        Arc::new(MemoryVault::default()),
    )
    .await
    .unwrap();
    let report = reopened.verify_integrity().await.unwrap();
    assert!(report.runtime_ok && report.foreign_key_violations == 0);
    assert!(reopened.message(&conv, "m-ro").await.unwrap().is_some());
}

#[tokio::test]
async fn fault_injection_external_lock_contention_returns_busy_and_recovers() {
    let directory = tempfile::tempdir().unwrap();
    let config_db = directory.path().join("config.db");
    let runtime_db = directory.path().join("runtime.db");
    let store = Store::connect_databases_with_vault(
        &format!("sqlite://{}", config_db.display()),
        &format!("sqlite://{}", runtime_db.display()),
        Arc::new(MemoryVault::default()),
    )
    .await
    .unwrap();

    // Hold an EXCLUSIVE lock from an external connection (simulating external lock / sharing contention).
    let blocker_pool = sqlx::sqlite::SqlitePoolOptions::new()
        .max_connections(1)
        .connect_with(sqlx::sqlite::SqliteConnectOptions::new().filename(&runtime_db))
        .await
        .unwrap();
    let mut blocker = blocker_pool.acquire().await.unwrap();
    sqlx::query("BEGIN EXCLUSIVE")
        .execute(&mut *blocker)
        .await
        .unwrap();

    // A short-timeout contender hits SQLITE_BUSY cleanly instead of panicking or corrupting.
    let contender_pool = sqlx::sqlite::SqlitePoolOptions::new()
        .max_connections(1)
        .connect_with(
            sqlx::sqlite::SqliteConnectOptions::new()
                .filename(&runtime_db)
                .busy_timeout(std::time::Duration::from_millis(50)),
        )
        .await
        .unwrap();
    let busy_err = sqlx::query(
        "INSERT INTO storage_events (created_at_ms, trigger_kind, action, summary_json)
         VALUES (1, 'test', 'contend', '{}')",
    )
    .execute(&contender_pool)
    .await;
    assert!(
        busy_err.is_err(),
        "contending writer must receive SQLITE_BUSY"
    );
    contender_pool.close().await;

    // Release exclusive lock and verify normal Store writes succeed cleanly.
    sqlx::query("ROLLBACK")
        .execute(&mut *blocker)
        .await
        .unwrap();
    drop(blocker);
    blocker_pool.close().await;

    let conv = ConversationId::new("conv-after-lock");
    store
        .import_checkpoint(&conv, &[fixtures::user("m-1", "recovered after lock")])
        .await
        .unwrap();
    assert!(store.verify_integrity().await.unwrap().runtime_ok);
}

#[tokio::test]
async fn fault_injection_corrupted_cas_blob_is_rejected_on_read() {
    let directory = tempfile::tempdir().unwrap();
    let config_db = directory.path().join("config.db");
    let runtime_db = directory.path().join("runtime.db");
    let store = Store::connect_databases_with_vault(
        &format!("sqlite://{}", config_db.display()),
        &format!("sqlite://{}", runtime_db.display()),
        Arc::new(MemoryVault::default()),
    )
    .await
    .unwrap();

    let payload = b"authentic-image-payload-bytes";
    let blob_id = store.put_blob(payload).await.unwrap();
    assert_eq!(
        store.get_blob(&blob_id).await.unwrap().as_deref(),
        Some(payload.as_slice())
    );

    // Corrupt the on-disk CAS blob file directly (simulating silent bit-rot / partial I/O).
    let hex = blob_id.to_hex();
    let blob_path = directory
        .path()
        .join("objects")
        .join("sha256")
        .join(&hex[0..2])
        .join(&hex[2..4])
        .join(format!("{hex}.blob"));
    assert!(
        blob_path.exists(),
        "expected CAS file at {}",
        blob_path.display()
    );
    std::fs::write(&blob_path, b"corrupted-disk-sector-bytes").unwrap();

    let err = store.get_blob(&blob_id).await.unwrap_err();
    assert!(
        err.to_string().contains("SHA-256"),
        "expected SHA-256 integrity error, got: {err}"
    );
}

#[test]
fn fuzz_connect_frames_and_json_stream_never_panic_on_adversarial_inputs() {
    let mut seed: u64 = 0xDEAD_BEEF_CAFE_BABE;
    let mut next_u64 = || -> u64 {
        seed = seed
            .wrapping_mul(6364136223846793005)
            .wrapping_add(1442695040888963407);
        seed
    };

    // 1. 1,000 arbitrary mutated Connect frame byte buffers.
    for _ in 0..1_000 {
        let len = (next_u64() % 128) as usize;
        let bytes: Vec<u8> = (0..len).map(|_| (next_u64() >> 33) as u8).collect();
        let _ = connect::decode_frames(&bytes);
    }

    // 2. 1,000 adversarial JSON streaming payloads split into irregular chunks.
    const ALPHABET: &[u8] = b"{}[]\":,\\ntrufals0123456789 \t\n\ruabcdefXY!@#";
    for _ in 0..1_000 {
        let len = (next_u64() % 96) as usize;
        let mut s = String::with_capacity(len);
        for _ in 0..len {
            let ch = ALPHABET[(next_u64() as usize) % ALPHABET.len()] as char;
            s.push(ch);
        }
        let mut parser = json_stream::JsonStringFields::default();
        for chunk in s.as_bytes().chunks(3) {
            if let Ok(part) = std::str::from_utf8(chunk) {
                let _ = parser.push(part);
            }
        }
    }

    // 3. Valid multi-field streaming JSON produces identical deltas regardless of chunk size.
    let valid = r#"{"path":"src/main.rs","content":"hello \"world\"\nline2","count":42,"nested":{"a":[1,2]}}"#;
    let mut whole = json_stream::JsonStringFields::default();
    let whole_events = whole.push(valid).unwrap();
    let mut char_by_char = json_stream::JsonStringFields::default();
    let mut split_events = Vec::new();
    for ch in valid.chars() {
        let mut buf = [0u8; 4];
        split_events.extend(char_by_char.push(ch.encode_utf8(&mut buf)).unwrap());
    }
    let collect_field = |events: &[json_stream::StringFieldEvent], field: &str| -> String {
        events
            .iter()
            .filter_map(|e| match e {
                json_stream::StringFieldEvent::Delta { name, text } if name == field => {
                    Some(text.as_str())
                }
                _ => None,
            })
            .collect()
    };
    assert_eq!(
        collect_field(&whole_events, "content"),
        collect_field(&split_events, "content")
    );
    assert_eq!(collect_field(&split_events, "path"), "src/main.rs");
}

#[tokio::test]
async fn fuzz_portable_archive_import_rejects_mutated_zip_buffers_without_panicking() {
    let (_directory, store) = fixtures::temp_store().await;
    let valid_zip = store.export_portable_archive().await.unwrap();

    let mut seed: u64 = 0x1234_5678_9ABC_DEF0;
    let mut next_u64 = || -> u64 {
        seed = seed.wrapping_mul(6364136223846793005).wrapping_add(1);
        seed
    };

    // 100 random byte buffers + 100 bit-flipped / truncated copies of a valid archive.
    for i in 0..200 {
        let buf = if i < 100 {
            let len = (next_u64() % 256) as usize;
            (0..len)
                .map(|_| (next_u64() >> 33) as u8)
                .collect::<Vec<_>>()
        } else if i < 150 {
            let cut = ((next_u64() as usize) % valid_zip.len().max(1)).max(1);
            valid_zip[..cut.min(valid_zip.len().saturating_sub(1))].to_vec()
        } else {
            let mut mutated = valid_zip.clone();
            let pos = (next_u64() as usize) % mutated.len();
            mutated[pos] ^= 0xFF;
            mutated
        };
        let result = store.import_portable_archive(&buf, false).await;
        if i < 150 {
            assert!(
                result.is_err(),
                "random or truncated archive iteration {i} must be rejected cleanly"
            );
        }
        // Single-byte flips inside non-payload ZIP metadata (such as DOS mtime)
        // can legitimately remain valid while all payload/manifest flips fail;
        // either way the parser must never panic and the store must stay healthy.
    }
    assert!(store.verify_integrity().await.unwrap().runtime_ok);
}

#[tokio::test]
async fn trace_owner_lookup_uses_the_digest_index() {
    let (_dir, store) = fixtures::temp_store().await;
    let sql:String=sqlx::query_scalar("SELECT name FROM sqlite_master WHERE type='index' AND tbl_name='cursor_run_trace_artifacts' AND name='cursor_run_trace_artifacts_digest'").fetch_one(store.pool()).await.unwrap();
    let plans = sqlx::query_as::<_, (i64, i64, i64, String)>(
        "EXPLAIN QUERY PLAN SELECT 1 FROM cursor_run_trace_artifacts WHERE digest=?",
    )
    .bind(vec![0u8; 32])
    .fetch_all(store.pool())
    .await
    .unwrap();
    assert!(plans.iter().any(|plan| plan.3.contains(&sql)));
}
