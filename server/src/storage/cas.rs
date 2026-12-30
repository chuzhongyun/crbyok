//! Immutable content-addressed storage for Cursor payloads.
//!
//! Images, protocol/context blobs, and trace artifacts are written outside
//! SQLite as SHA-256 objects under `runtime/objects/sha256/aa/bb/<hex>.blob`.
//! The runtime database keeps only typed metadata (`cas_objects`) and owner
//! references (`message_attachments`, `cursor_run_trace_artifacts`), so SQLite
//! never holds a multi-megabyte payload and GC never has to parse JSON.
//!
//! Write protocol, in order:
//!
//! 1. create an unpredictable `create_new` staging file on the same filesystem;
//! 2. write the bytes and fsync;
//! 3. atomically rename into the two-level digest path;
//! 4. insert the metadata row.
//!
//! A crash can only leave an unreferenced staging file or object, never a
//! reference to a partial payload. Startup removes staging leftovers and retries
//! interrupted deletions.
use std::{
    collections::HashMap,
    path::{Path, PathBuf},
    sync::Arc,
};

use base64::{engine::general_purpose::STANDARD, Engine};
use serde::Serialize;
use sha2::{Digest, Sha256};
use tokio::{fs::OpenOptions, io::AsyncWriteExt, sync::Mutex as AsyncMutex};

use crate::{Error, Result};

use super::{now_ms, Store};

/// SHA-256 identity of an object. Cursor's wire protocol calls this a `BlobID`.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct BlobId([u8; 32]);

impl BlobId {
    pub fn digest(data: &[u8]) -> Self {
        Self(Sha256::digest(data).into())
    }

    pub fn from_bytes(bytes: &[u8]) -> Result<Self> {
        let value: [u8; 32] = bytes.try_into().map_err(|_| {
            Error::Protocol(format!("BlobID must be 32 bytes, got {}", bytes.len()))
        })?;
        Ok(Self(value))
    }

    pub fn from_base64(value: &str) -> Result<Self> {
        let decoded = STANDARD
            .decode(value)
            .map_err(|error| Error::Protocol(format!("invalid BlobID base64: {error}")))?;
        Self::from_bytes(&decoded)
    }

    pub fn as_bytes(&self) -> &[u8; 32] {
        &self.0
    }

    pub fn to_base64(&self) -> String {
        STANDARD.encode(self.0)
    }

    pub fn to_hex(&self) -> String {
        hex::encode(self.0)
    }
}

/// Why an object exists. `image` is referenced by a Message, `trace` by a trace
/// artifact, and `cache` only by `created_at_ms` (protocol/context cache).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ObjectKind {
    Image,
    Trace,
    Cache,
}

impl ObjectKind {
    fn as_str(self) -> &'static str {
        match self {
            Self::Image => "image",
            Self::Trace => "trace",
            Self::Cache => "cache",
        }
    }
}

/// Filesystem roots for objects, staging, and trash. All three live on the same
/// filesystem as the runtime database so rename is atomic.
#[derive(Clone, Debug)]
pub(crate) struct ObjectPaths {
    pub objects: PathBuf,
    pub staging: PathBuf,
    pub trash: PathBuf,
}

impl ObjectPaths {
    /// `runtime/objects/sha256`, `runtime/staging`, `runtime/trash`.
    pub(crate) fn under(runtime_dir: &Path) -> Self {
        Self {
            objects: runtime_dir.join("objects").join("sha256"),
            staging: runtime_dir.join("staging"),
            trash: runtime_dir.join("trash"),
        }
    }
}

#[derive(Clone)]
pub(crate) enum ObjectBackend {
    Filesystem(ObjectPaths),
    /// Lite mode keeps its runtime database in private memory; its objects are
    /// process-local too, so a launch never leaves files behind.
    Memory(Arc<AsyncMutex<HashMap<BlobId, Vec<u8>>>>),
}

#[derive(Clone)]
pub(crate) struct ObjectStore {
    backend: ObjectBackend,
}

/// What one GC/recovery pass did.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize)]
pub struct CasSweepReport {
    pub removed_objects: i64,
    pub removed_bytes: i64,
    /// Objects that were already unreferenced but not old enough to delete.
    pub retained_recent: i64,
    /// Metadata rows whose file is missing.
    pub missing_objects: i64,
    /// Staging or trash entries removed at startup.
    pub cleaned_entries: i64,
    /// Deletions that failed (for example a Windows sharing violation).
    pub failed_deletes: i64,
}

impl CasSweepReport {
    pub fn is_empty(self) -> bool {
        self == Self::default()
    }
}

/// How long a staging file may sit around. Anything older belongs to a crashed
/// or failed write and is safe to delete.
const STAGING_TTL_MS: i64 = 60 * 60 * 1000;

/// Cutoffs for one sweep, in epoch milliseconds.
pub struct SweepCutoffs {
    pub image_grace_ms: i64,
    pub trace_cutoff_ms: i64,
    pub cache_cutoff_ms: i64,
}

impl ObjectStore {
    pub(crate) fn filesystem(paths: ObjectPaths) -> Self {
        Self {
            backend: ObjectBackend::Filesystem(paths),
        }
    }

    pub(crate) fn memory() -> Self {
        Self {
            backend: ObjectBackend::Memory(Arc::new(AsyncMutex::new(HashMap::new()))),
        }
    }

    async fn write(&self, id: &BlobId, data: &[u8]) -> Result<()> {
        match &self.backend {
            ObjectBackend::Memory(objects) => {
                objects.lock().await.insert(id.clone(), data.to_vec());
                Ok(())
            }
            ObjectBackend::Filesystem(paths) => write_object_file(paths, id, data).await,
        }
    }

    async fn read(&self, id: &BlobId) -> Result<Option<Vec<u8>>> {
        match &self.backend {
            ObjectBackend::Memory(objects) => Ok(objects.lock().await.get(id).cloned()),
            ObjectBackend::Filesystem(paths) => {
                match tokio::fs::read(object_path(paths, id)).await {
                    Ok(data) => {
                        if BlobId::digest(&data) != *id {
                            return Err(Error::Store(format!(
                                "CAS object {} failed SHA-256 integrity verification",
                                id.to_hex()
                            )));
                        }
                        Ok(Some(data))
                    }
                    Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(None),
                    Err(error) => Err(error.into()),
                }
            }
        }
    }

    /// Moves the object out of the live tree, then deletes it.
    ///
    /// The move is the crash-safe step: a crash between the move and the delete
    /// leaves only a trash entry, which startup removes.
    async fn remove(&self, id: &BlobId) -> Result<()> {
        match &self.backend {
            ObjectBackend::Memory(objects) => {
                objects.lock().await.remove(id);
                Ok(())
            }
            ObjectBackend::Filesystem(paths) => {
                remove_object_file(paths, id).await?;
                Ok(())
            }
        }
    }

    /// Removes stale staging files (no writer can own them before startup) and
    /// trash entries left by an interrupted delete.
    /// Empties staging and trash.
    ///
    /// `modified_before_ms` bounds the entries: startup passes `None` and removes
    /// everything, while a periodic sweep passes a cutoff so a write that is
    /// still staging right now is not deleted underneath its writer.
    async fn clean_transient(&self, modified_before_ms: Option<i64>) -> Result<i64> {
        let ObjectBackend::Filesystem(paths) = &self.backend else {
            return Ok(0);
        };
        let mut cleaned = 0;
        for directory in [&paths.staging, &paths.trash] {
            cleaned += empty_directory(directory, modified_before_ms).await?;
        }
        Ok(cleaned)
    }

    /// Best-effort file check used by startup reconciliation.
    async fn contains_file(&self, id: &BlobId) -> bool {
        match &self.backend {
            ObjectBackend::Memory(objects) => objects.lock().await.contains_key(id),
            ObjectBackend::Filesystem(paths) => {
                tokio::fs::metadata(object_path(paths, id)).await.is_ok()
            }
        }
    }
}

impl Store {
    /// Stores an object owned by nothing yet, or linked into a Message
    /// attachment or trace artifact by the caller.
    pub(crate) async fn put_object(&self, kind: ObjectKind, data: &[u8]) -> Result<BlobId> {
        let blob_id = BlobId::digest(data);
        self.put_object_with_id(kind, &blob_id, data).await?;
        Ok(blob_id)
    }

    async fn put_object_with_id(
        &self,
        kind: ObjectKind,
        blob_id: &BlobId,
        data: &[u8],
    ) -> Result<()> {
        self.objects.write(blob_id, data).await?;
        // The metadata row is deliberately written after the payload so a crash
        // can leave an unreferenced object, never a reference to a partial one.
        sqlx::query(
            "INSERT INTO cas_objects(digest, kind, byte_count, created_at_ms)
             VALUES (?, ?, ?, ?)
             ON CONFLICT(digest) DO UPDATE SET
                 byte_count = excluded.byte_count,
                 created_at_ms = excluded.created_at_ms",
        )
        .bind(blob_id.as_bytes().as_slice())
        .bind(kind.as_str())
        .bind(data.len() as i64)
        .bind(now_ms())
        .execute(&self.pool)
        .await?;
        Ok(())
    }

    /// Protocol/context cache payload.
    pub async fn put_blob(&self, data: &[u8]) -> Result<BlobId> {
        self.put_object(ObjectKind::Cache, data).await
    }

    /// Image payload owned by a Message.
    pub(crate) async fn put_image_blob(&self, data: &[u8]) -> Result<BlobId> {
        self.put_object(ObjectKind::Image, data).await
    }

    /// Stores a fresh turn blob and drops the superseded one when nothing else
    /// references it.
    pub async fn replace_turn_blob(
        &self,
        previous: Option<&BlobId>,
        data: &[u8],
    ) -> Result<BlobId> {
        let blob_id = self.put_object(ObjectKind::Cache, data).await?;
        if let Some(previous) = previous.filter(|previous| *previous != &blob_id) {
            self.delete_object_if_unreferenced(previous).await?;
        }
        Ok(blob_id)
    }

    pub async fn get_blob(&self, blob_id: &BlobId) -> Result<Option<Vec<u8>>> {
        self.objects.read(blob_id).await
    }

    /// Deletes the object only when no typed owner references it.
    pub(crate) async fn delete_object_if_unreferenced(&self, blob_id: &BlobId) -> Result<bool> {
        if self.object_is_referenced(blob_id).await? {
            return Ok(false);
        }
        self.delete_object_metadata(blob_id).await
    }

    async fn object_is_referenced(&self, blob_id: &BlobId) -> Result<bool> {
        Ok(sqlx::query_scalar::<_, bool>(
            "SELECT EXISTS(SELECT 1 FROM message_attachments WHERE digest = ?1)
                 OR EXISTS(SELECT 1 FROM cursor_run_trace_artifacts WHERE digest = ?1)",
        )
        .bind(blob_id.as_bytes().as_slice())
        .fetch_one(&self.pool)
        .await?)
    }

    /// Marks the metadata row `deleting`, moves the payload to trash, then
    /// removes both. A failed file delete leaves the row for the next sweep.
    async fn delete_object_metadata(&self, blob_id: &BlobId) -> Result<bool> {
        let marked = sqlx::query(
            "UPDATE cas_objects SET state = 'deleting'
             WHERE digest = ? AND state = 'live'",
        )
        .bind(blob_id.as_bytes().as_slice())
        .execute(&self.pool)
        .await?
        .rows_affected();
        if marked == 0 {
            return Ok(false);
        }
        self.finish_delete(blob_id).await
    }

    /// Second half of the delete protocol: the row must already say `deleting`.
    ///
    /// Startup recovery calls this for deletes a crash interrupted, which is why
    /// it does not require the row to still be `live`.
    async fn finish_delete(&self, blob_id: &BlobId) -> Result<bool> {
        match self.objects.remove(blob_id).await {
            Ok(()) => {}
            Err(error) => {
                tracing::warn!(
                    digest = %blob_id.to_hex(),
                    %error,
                    "object is on the garbage list but could not be deleted; keeping it for the next sweep"
                );
                return Ok(false);
            }
        }
        sqlx::query("DELETE FROM cas_objects WHERE digest = ? AND state = 'deleting'")
            .bind(blob_id.as_bytes().as_slice())
            .execute(&self.pool)
            .await?;
        Ok(true)
    }

    /// Startup: removes staging/trash leftovers, retries interrupted deletes,
    /// and counts metadata rows whose payload is missing.
    pub async fn recover_objects(&self) -> Result<CasSweepReport> {
        let mut report = self.recover_object_writes().await?;
        report.missing_objects = self.audit_live_objects().await?;
        Ok(report)
    }

    /// Must finish before accepting any new object writes or starting GC.
    pub(crate) async fn recover_object_writes(&self) -> Result<CasSweepReport> {
        let mut report = CasSweepReport {
            cleaned_entries: self.objects.clean_transient(None).await?,
            ..CasSweepReport::default()
        };
        let deleting = sqlx::query_scalar::<_, Vec<u8>>(
            "SELECT digest FROM cas_objects WHERE state = 'deleting'",
        )
        .fetch_all(&self.pool)
        .await?;
        for raw in deleting {
            let blob_id = BlobId::from_bytes(&raw)?;
            if self.finish_delete(&blob_id).await? {
                report.removed_objects += 1;
            } else {
                report.failed_deletes += 1;
            }
        }
        Ok(report)
    }

    /// Diagnostic only. Recheck missing entries against the live set because
    /// retention can legitimately remove an object after the initial query.
    pub(crate) async fn audit_live_objects(&self) -> Result<i64> {
        let live = sqlx::query_scalar::<_, Vec<u8>>(
            "SELECT digest FROM cas_objects WHERE state = 'live' ORDER BY created_at_ms LIMIT 10000",
        ).fetch_all(&self.pool).await?;
        let mut missing = 0;
        for batch in live.chunks(128) {
            let mut candidates = Vec::new();
            for raw in batch {
                let Ok(id) = BlobId::from_bytes(raw) else {
                    continue;
                };
                if !self.objects.contains_file(&id).await {
                    candidates.push(raw);
                }
            }
            if !candidates.is_empty() {
                let mut query = sqlx::QueryBuilder::<sqlx::Sqlite>::new(
                    "SELECT COUNT(*) FROM cas_objects WHERE state = 'live' AND digest IN (",
                );
                let mut list = query.separated(",");
                for raw in candidates {
                    list.push_bind(raw);
                }
                query.push(")");
                missing += query
                    .build_query_scalar::<i64>()
                    .fetch_one(&self.pool)
                    .await?;
            }
        }
        Ok(missing)
    }

    /// Deletes objects no typed owner references once their category cutoff has
    /// passed. Referenced objects are never removed, whatever their age.
    pub async fn sweep_objects(&self, cutoffs: &SweepCutoffs) -> Result<CasSweepReport> {
        let rows = sqlx::query_as::<_, (Vec<u8>, i64, String, i64)>(
            "SELECT c.digest, c.byte_count, c.kind, c.created_at_ms FROM cas_objects c
             WHERE c.state = 'live'
               AND c.created_at_ms < CASE c.kind
                   WHEN 'cache' THEN ?1
                   WHEN 'trace' THEN ?2
                   ELSE ?3
               END
               AND c.digest NOT IN (
                   SELECT digest FROM message_attachments
                   UNION ALL
                   SELECT digest FROM cursor_run_trace_artifacts
               )",
        )
        .bind(cutoffs.cache_cutoff_ms)
        .bind(cutoffs.trace_cutoff_ms)
        .bind(cutoffs.image_grace_ms)
        .fetch_all(&self.pool)
        .await?;

        let mut report = CasSweepReport {
            cleaned_entries: self
                .objects
                .clean_transient(Some(now_ms() - STAGING_TTL_MS))
                .await?,
            ..CasSweepReport::default()
        };
        for (raw, byte_count, _kind, _created_at_ms) in rows {
            let Ok(blob_id) = BlobId::from_bytes(&raw) else {
                continue;
            };
            if self.delete_object_metadata(&blob_id).await? {
                report.removed_objects += 1;
                report.removed_bytes = report.removed_bytes.saturating_add(byte_count);
            } else {
                report.failed_deletes += 1;
            }
        }
        if report.removed_objects > 0 {
            tracing::info!(
                removed_objects = report.removed_objects,
                removed_bytes = report.removed_bytes,
                "CAS sweep finished"
            );
        }
        Ok(report)
    }

    /// Deletes the objects in `candidates` that no owner references any more.
    ///
    /// Called after the owning rows were committed as deleted: only then can SQL
    /// prove an object unreachable. A shared payload simply stays.
    pub(crate) async fn reclaim_objects(&self, candidates: &[BlobId]) -> Result<i64> {
        let mut removed = 0;
        for blob_id in candidates {
            if self.delete_object_if_unreferenced(blob_id).await? {
                removed += 1;
            }
        }
        Ok(removed)
    }

    /// Live object count and bytes.
    pub async fn object_usage(&self) -> Result<(i64, i64)> {
        Ok(sqlx::query_as::<_, (i64, i64)>(
            "SELECT COUNT(*), COALESCE(SUM(byte_count), 0) FROM cas_objects",
        )
        .fetch_one(&self.pool)
        .await?)
    }
}

fn object_path(paths: &ObjectPaths, id: &BlobId) -> PathBuf {
    let hex = id.to_hex();
    paths
        .objects
        .join(&hex[0..2])
        .join(&hex[2..4])
        .join(format!("{hex}.blob"))
}

async fn write_object_file(paths: &ObjectPaths, id: &BlobId, data: &[u8]) -> Result<()> {
    let path = object_path(paths, id);
    if tokio::fs::metadata(&path).await.is_ok() {
        return Ok(());
    }
    if let Some(parent) = path.parent() {
        create_private_dir_all(parent).await?;
    }
    create_private_dir_all(&paths.staging).await?;
    let staging = paths.staging.join(format!("{}.part", uuid::Uuid::new_v4()));
    let mut options = OpenOptions::new();
    options.write(true).create_new(true);
    let mut file = options
        .open(&staging)
        .await
        .map_err(|error| Error::Store(format!("cannot create CAS staging file: {error}")))?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        file.set_permissions(std::fs::Permissions::from_mode(0o600))
            .await?;
    }
    let result = async {
        file.write_all(data).await?;
        file.sync_all().await?;
        Ok::<(), std::io::Error>(())
    }
    .await;
    drop(file);
    if let Err(error) = result {
        let _ = tokio::fs::remove_file(&staging).await;
        return Err(error.into());
    }
    match tokio::fs::rename(&staging, &path).await {
        Ok(()) => {}
        Err(error) => {
            // Windows refuses to replace an existing file. Content addressing
            // makes that harmless: the existing payload is byte-identical.
            if tokio::fs::metadata(&path).await.is_ok() {
                let _ = tokio::fs::remove_file(&staging).await;
            } else {
                let _ = tokio::fs::remove_file(&staging).await;
                return Err(Error::Store(format!(
                    "cannot publish CAS object {}: {error}",
                    id.to_hex()
                )));
            }
        }
    }
    if let Some(parent) = path.parent() {
        sync_directory(parent).await;
    }
    Ok(())
}

async fn remove_object_file(paths: &ObjectPaths, id: &BlobId) -> Result<()> {
    let path = object_path(paths, id);
    if tokio::fs::metadata(&path).await.is_err() {
        return Ok(());
    }
    create_private_dir_all(&paths.trash).await?;
    let trash = paths.trash.join(format!("{}.trash", uuid::Uuid::new_v4()));
    match tokio::fs::rename(&path, &trash).await {
        Ok(()) => {
            tokio::fs::remove_file(&trash).await.map_err(|error| {
                Error::Store(format!(
                    "cannot remove trashed CAS object {}: {error}",
                    id.to_hex()
                ))
            })?;
            Ok(())
        }
        Err(error) => Err(Error::Store(format!(
            "cannot move CAS object {} to trash: {error}",
            id.to_hex()
        ))),
    }
}

async fn create_private_dir_all(path: &Path) -> Result<()> {
    #[cfg(unix)]
    {
        let mut builder = tokio::fs::DirBuilder::new();
        builder.recursive(true).mode(0o700);
        builder
            .create(path)
            .await
            .map_err(|error| Error::Store(format!("cannot create {}: {error}", path.display())))?;
    }
    #[cfg(not(unix))]
    {
        tokio::fs::create_dir_all(path)
            .await
            .map_err(|error| Error::Store(format!("cannot create {}: {error}", path.display())))?;
    }
    Ok(())
}

async fn empty_directory(path: &Path, modified_before_ms: Option<i64>) -> Result<i64> {
    let mut entries = match tokio::fs::read_dir(path).await {
        Ok(entries) => entries,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(0),
        Err(error) => return Err(error.into()),
    };
    let mut removed = 0;
    while let Some(entry) = entries.next_entry().await? {
        let entry_path = entry.path();
        let metadata = entry.metadata().await?;
        if let Some(cutoff_ms) = modified_before_ms {
            let modified_ms = metadata
                .modified()
                .ok()
                .and_then(|time| time.duration_since(std::time::UNIX_EPOCH).ok())
                .map(|elapsed| elapsed.as_millis() as i64);
            if modified_ms.is_none_or(|modified_ms| modified_ms >= cutoff_ms) {
                continue;
            }
        }
        let result = if metadata.is_dir() {
            tokio::fs::remove_dir_all(&entry_path).await
        } else {
            tokio::fs::remove_file(&entry_path).await
        };
        match result {
            Ok(()) => removed += 1,
            Err(error) => {
                tracing::warn!(path = %entry_path.display(), %error, "cannot clean CAS transient file")
            }
        }
    }
    Ok(removed)
}

/// Best-effort directory fsync so a rename survives a crash on POSIX.
async fn sync_directory(path: &Path) {
    #[cfg(unix)]
    {
        let path = path.to_owned();
        let _ = tokio::task::spawn_blocking(move || {
            if let Ok(directory) = std::fs::File::open(&path) {
                let _ = directory.sync_all();
            }
        })
        .await;
    }
    #[cfg(not(unix))]
    {
        let _ = path;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn paths(directory: &Path) -> ObjectPaths {
        ObjectPaths::under(directory)
    }

    #[tokio::test]
    async fn filesystem_objects_round_trip_and_never_live_in_sqlite() {
        let directory = tempfile::tempdir().unwrap();
        let store = Store::connect_databases(
            &format!(
                "sqlite://{}",
                directory.path().join("config.sqlite3").display()
            ),
            &format!(
                "sqlite://{}",
                directory.path().join("runtime.sqlite3").display()
            ),
        )
        .await
        .unwrap();
        let data = b"an image payload";
        let id = store.put_image_blob(data).await.unwrap();
        assert_eq!(
            store.get_blob(&id).await.unwrap().as_deref(),
            Some(data.as_slice())
        );
        let path = object_path(&paths(directory.path()), &id);
        assert!(path.exists(), "{} must exist", path.display());
        assert_eq!(std::fs::read(&path).unwrap(), data);
        let tables: Vec<String> = sqlx::query_scalar(
            "SELECT name FROM sqlite_master WHERE type = 'table' AND name IN ('blobs', 'blob_edges')",
        )
        .fetch_all(store.pool())
        .await
        .unwrap();
        assert!(tables.is_empty(), "SQLite must not hold payload tables");
        let (count, bytes) = store.object_usage().await.unwrap();
        assert_eq!(count, 1);
        assert_eq!(bytes, data.len() as i64);
    }

    #[tokio::test]
    async fn staging_leftovers_and_missing_objects_are_reported_at_startup() {
        let directory = tempfile::tempdir().unwrap();
        let store = Store::connect_databases(
            &format!(
                "sqlite://{}",
                directory.path().join("config.sqlite3").display()
            ),
            &format!(
                "sqlite://{}",
                directory.path().join("runtime.sqlite3").display()
            ),
        )
        .await
        .unwrap();
        let id = store.put_blob(b"payload").await.unwrap();
        let paths = paths(directory.path());
        tokio::fs::create_dir_all(&paths.staging).await.unwrap();
        tokio::fs::write(paths.staging.join("leftover.part"), b"partial")
            .await
            .unwrap();
        tokio::fs::remove_file(object_path(&paths, &id))
            .await
            .unwrap();

        let report = store.recover_objects().await.unwrap();
        assert_eq!(report.cleaned_entries, 1);
        assert_eq!(report.missing_objects, 1);
        assert!(!paths.staging.join("leftover.part").exists());
    }

    #[tokio::test]
    async fn sweep_keeps_referenced_objects_and_honours_category_cutoffs() {
        let directory = tempfile::tempdir().unwrap();
        let store = Store::connect_databases(
            &format!(
                "sqlite://{}",
                directory.path().join("config.sqlite3").display()
            ),
            &format!(
                "sqlite://{}",
                directory.path().join("runtime.sqlite3").display()
            ),
        )
        .await
        .unwrap();
        let cache = store.put_blob(b"old cache").await.unwrap();
        let referenced = store.put_blob(b"referenced cache").await.unwrap();
        sqlx::query("UPDATE cas_objects SET created_at_ms = 0")
            .execute(store.pool())
            .await
            .unwrap();
        sqlx::query("INSERT INTO conversations(conversation_id, updated_at_ms) VALUES ('c', 0)")
            .execute(store.pool())
            .await
            .unwrap();
        sqlx::query(
            "INSERT INTO messages(conversation_id, message_id, role, origin, payload_json, created_at_ms)
             VALUES ('c', 'm', 'user', 'user', '{}', 0)",
        )
        .execute(store.pool())
        .await
        .unwrap();
        sqlx::query(
            "INSERT INTO message_attachments(conversation_id, message_id, digest) VALUES ('c', 'm', ?)",
        )
        .bind(referenced.as_bytes().as_slice())
        .execute(store.pool())
        .await
        .unwrap();

        let report = store
            .sweep_objects(&SweepCutoffs {
                image_grace_ms: i64::MAX,
                trace_cutoff_ms: i64::MAX,
                cache_cutoff_ms: 1,
            })
            .await
            .unwrap();
        assert_eq!(report.removed_objects, 1);
        assert!(store.get_blob(&cache).await.unwrap().is_none());
        assert_eq!(
            store.get_blob(&referenced).await.unwrap().as_deref(),
            Some(b"referenced cache".as_slice())
        );
    }

    #[tokio::test]
    async fn crashing_between_move_and_delete_is_finished_by_recovery() {
        let directory = tempfile::tempdir().unwrap();
        let store = Store::connect_databases(
            &format!(
                "sqlite://{}",
                directory.path().join("config.sqlite3").display()
            ),
            &format!(
                "sqlite://{}",
                directory.path().join("runtime.sqlite3").display()
            ),
        )
        .await
        .unwrap();
        let id = store.put_blob(b"to delete").await.unwrap();
        sqlx::query("UPDATE cas_objects SET state = 'deleting'")
            .execute(store.pool())
            .await
            .unwrap();
        let report = store.recover_objects().await.unwrap();
        assert_eq!(report.removed_objects, 1);
        let remaining: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM cas_objects")
            .fetch_one(store.pool())
            .await
            .unwrap();
        assert_eq!(remaining, 0);
        assert!(store.get_blob(&id).await.unwrap().is_none());
    }

    #[tokio::test]
    async fn memory_stores_keep_objects_in_private_memory() {
        let store = Store::connect("sqlite::memory:").await.unwrap();
        let id = store.put_blob(b"ephemeral").await.unwrap();
        assert_eq!(
            store.get_blob(&id).await.unwrap().as_deref(),
            Some(b"ephemeral".as_slice())
        );
        assert!(store.recover_objects().await.unwrap().is_empty());
    }
}
