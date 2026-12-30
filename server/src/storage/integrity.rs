//! Runtime integrity policy. A missing or consumed receipt always means full preflight.
//! Only App, while holding the instance lock, can issue another receipt.
use super::{migrations, now_ms, sqlite::sidecar, Store};
use crate::{Error, Result};
use serde::{Deserialize, Serialize};
use sqlx::{sqlite::SqliteConnectOptions, Connection, SqliteConnection, SqlitePool};
use std::{
    fs,
    io::{Read, Write},
    path::Path,
    sync::atomic::{AtomicBool, AtomicI64, Ordering},
    time::{Duration, Instant, SystemTime},
};
use tokio_util::sync::CancellationToken;

const AUDIT_INTERVAL: i64 = 6 * 3_600_000;

#[derive(Serialize, Deserialize, PartialEq)]
struct Fingerprint {
    bytes: u64,
    modified: SystemTime,
    created: Option<SystemTime>,
    #[cfg(unix)]
    inode: u64,
    #[cfg(unix)]
    device: u64,
    header: Vec<u8>,
}

fn fingerprint(path: &Path) -> std::io::Result<Fingerprint> {
    #[cfg(unix)]
    use std::os::unix::fs::MetadataExt;
    for suffix in ["-wal", "-journal"] {
        match fs::symlink_metadata(sidecar(path, suffix)) {
            Ok(m) if m.is_file() && m.len() == 0 => (),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => (),
            _ => return Err(std::io::Error::other("pending SQLite journal")),
        }
    }
    let meta = fs::symlink_metadata(path)?;
    if !meta.is_file() {
        return Err(std::io::Error::other("expected regular database"));
    }
    let mut header = vec![0; 100];
    fs::File::open(path)?.read_exact(&mut header)?;
    Ok(Fingerprint {
        bytes: meta.len(),
        modified: meta.modified()?,
        created: meta.created().ok(),
        #[cfg(unix)]
        inode: meta.ino(),
        #[cfg(unix)]
        device: meta.dev(),
        header,
    })
}

#[derive(Serialize, Deserialize)]
struct Receipt {
    layout: u32,
    migration: i64,
    generation: String,
    checked_ms: i64,
    file: Fingerprint,
}

#[derive(Default)]
pub(super) struct Integrity {
    pub(super) generation: String,
    managed: bool,
    checked_ms: AtomicI64,
    invalid: AtomicBool,
    fatal: CancellationToken,
}

impl Integrity {
    pub(super) fn new(managed: bool) -> Self {
        Self {
            generation: uuid::Uuid::new_v4().to_string(),
            managed,
            ..Self::default()
        }
    }

    pub(super) fn consume(&self, path: &Path) -> Result<Option<(String, i64)>> {
        let marker = sidecar(path, ".clean");
        let meta = match fs::symlink_metadata(&marker) {
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
            result => result?,
        };
        if !meta.is_file() {
            return Err(Error::Store("invalid runtime receipt file".into()));
        }
        let bytes = if meta.len() <= 4096 {
            fs::read(&marker)?
        } else {
            vec![]
        };
        // Invalidate the contents durably before opening SQLite, even if directory
        // metadata is replayed after power loss. Never truncate a hard-linked file.
        fs::remove_file(&marker)?;
        #[cfg(unix)]
        fs::File::open(
            path.parent()
                .filter(|p| !p.as_os_str().is_empty())
                .unwrap_or(Path::new(".")),
        )?
        .sync_all()?;
        let Ok(receipt) = serde_json::from_slice::<Receipt>(&bytes) else {
            return Ok(None);
        };
        // An unchanged, clean file can sit idle across upgrades and weekends.
        // Age schedules a read-only audit, never a new timestamp. If the audit
        // does not complete, finish_generation refuses to reissue this receipt.
        if receipt.layout != crate::config::STORAGE_LAYOUT_VERSION
            || receipt.migration != migrations::runtime_version()
            || receipt.checked_ms <= 0
            || receipt.checked_ms > now_ms()
            || fingerprint(path).ok().as_ref() != Some(&receipt.file)
        {
            return Ok(None);
        }
        Ok(Some((receipt.generation, receipt.checked_ms)))
    }

    pub(super) async fn matches(pool: &SqlitePool, generation: &str) -> Result<bool> {
        let id: i64 = sqlx::query_scalar("PRAGMA application_id")
            .fetch_one(pool)
            .await?;
        if id != super::sqlite::RUNTIME_APPLICATION_ID {
            return Ok(false);
        }
        let current: Option<String> =
            sqlx::query_scalar("SELECT generation FROM runtime_generation WHERE singleton=1")
                .fetch_optional(pool)
                .await?;
        Ok(current.as_deref() == Some(generation))
    }

    pub(super) async fn begin(&self, pool: &SqlitePool, previous: Option<i64>) -> Result<()> {
        if !self.managed {
            return Ok(());
        }
        sqlx::query("INSERT INTO runtime_generation(singleton,generation) VALUES (1,?) ON CONFLICT(singleton) DO UPDATE SET generation=excluded.generation")
            .bind(&self.generation).execute(pool).await?;
        let checked = previous.unwrap_or_else(now_ms);
        self.checked_ms.store(checked, Ordering::Release);
        Ok(())
    }
}

impl Store {
    pub(crate) fn invalidate_receipt(&self) {
        self.integrity.invalid.store(true, Ordering::Release);
    }
    pub(crate) fn integrity_failure(&self) -> CancellationToken {
        self.integrity.fatal.clone()
    }

    pub(crate) async fn finish_generation(&self) -> Result<()> {
        let state = &self.integrity;
        if !state.managed {
            return Ok(());
        };
        if self.is_memory() {
            return Ok(());
        }
        let _write = self.writes.lock_low().await;
        let checked_ms = state.checked_ms.load(Ordering::Acquire);
        if state.invalid.load(Ordering::Acquire)
            || !(0..AUDIT_INTERVAL).contains(&now_ms().saturating_sub(checked_ms))
        {
            return Ok(());
        }
        // Close both pools, including checked-out connections, before taking the
        // fingerprint. A timeout, failed checkpoint or unresolved WAL leaves no receipt.
        let (busy, _, _): (i64, i64, i64) = sqlx::query_as("PRAGMA wal_checkpoint(TRUNCATE)")
            .fetch_one(&self.pool)
            .await?;
        if busy != 0 {
            return Err(Error::Store("runtime checkpoint busy".into()));
        }
        tokio::join!(self.pool.close(), self.configuration_pool.close());
        let path = self.database_path();
        let receipt = Receipt {
            layout: crate::config::STORAGE_LAYOUT_VERSION,
            migration: migrations::runtime_version(),
            generation: state.generation.clone(),
            checked_ms,
            file: fingerprint(path)?,
        };
        let bytes = serde_json::to_vec(&receipt)?;
        let temp = sidecar(path, &format!(".clean.{}", state.generation));
        let mut marker = fs::File::create_new(&temp)?;
        marker.write_all(&bytes)?;
        marker.sync_all()?;
        drop(marker);
        fs::rename(temp, sidecar(path, ".clean"))?;
        Ok(())
    }

    pub(crate) async fn audit_runtime(&self, cancel: CancellationToken) -> Result<()> {
        let started = Instant::now();
        let options = SqliteConnectOptions::new()
            .filename(self.database_path())
            .read_only(true)
            .pragma("trusted_schema", "OFF")
            .busy_timeout(Duration::from_secs(1));
        let mut conn = SqliteConnection::connect_with(&options).await?;
        let wal = sidecar(self.database_path(), "-wal");
        let initial = super::sqlite::file_size_bytes(&wal);
        let stop = cancel.clone();
        conn.lock_handle()
            .await?
            .set_progress_handler(100_000, move || {
                !stop.is_cancelled()
                    && started.elapsed() < Duration::from_secs(90)
                    && super::sqlite::file_size_bytes(&wal).saturating_sub(initial)
                        < 64 * 1024 * 1024
            });
        let mut tx = conn.begin().await?;
        let check: String = sqlx::query_scalar("PRAGMA quick_check(1)")
            .fetch_one(&mut *tx)
            .await?;
        if check != "ok" {
            return Err(Error::Store(format!("runtime quick_check failed: {check}")));
        }
        if sqlx::query("PRAGMA foreign_key_check")
            .fetch_optional(&mut *tx)
            .await?
            .is_some()
        {
            return Err(Error::Store("runtime foreign key violation".into()));
        }
        tx.commit().await?;
        if cancel.is_cancelled() {
            return Err(Error::Cancelled);
        }
        self.integrity.checked_ms.store(now_ms(), Ordering::Release);
        tracing::info!(
            phase = "runtime_audit",
            elapsed_ms = started.elapsed().as_millis() as u64,
            "runtime integrity verified"
        );
        Ok(())
    }

    pub(crate) async fn supervise_integrity(&self, cancel: CancellationToken) {
        loop {
            let last = self.integrity.checked_ms.load(Ordering::Acquire);
            let wait = last
                .saturating_add(AUDIT_INTERVAL)
                .saturating_sub(now_ms())
                .clamp(5_000, AUDIT_INTERVAL);
            tokio::select! { _=cancel.cancelled()=>return, _=tokio::time::sleep(Duration::from_millis(wait as u64))=>() }
            if let Err(error) = self.audit_runtime(cancel.clone()).await {
                self.invalidate_receipt();
                // SQLITE_CORRUPT and SQLITE_NOTADB (including extended codes).
                let damaged = match &error {
                    Error::Store(_) => true,
                    Error::Database(sqlx::Error::Database(e)) => matches!(
                        e.code()
                            .and_then(|v| v.parse::<i32>().ok())
                            .map(|v| v & 255),
                        Some(11 | 26)
                    ),
                    _ => false,
                };
                if damaged {
                    tracing::error!(%error,"runtime integrity failure; stopping service");
                    let closing = self.pool.close();
                    self.integrity.fatal.cancel();
                    closing.await;
                } else if !cancel.is_cancelled() {
                    tracing::warn!(%error,"runtime audit incomplete; full check required next launch");
                }
                return;
            }
        }
    }
}
