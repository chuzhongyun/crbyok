//! Runtime reset: moves `runtime/` aside and starts a fresh one.
//!
//! The operation is requested by the control API and applied on the next
//! launch, before the runtime database is opened. Doing it in-process would
//! require swapping every cloned `Store` pool; instead the marker file keeps the
//! guarantee the plan asks for — the runtime directory moves aside atomically
//! and the config database, credentials, rules, and plugins are untouched.
use std::path::{Path, PathBuf};

use crate::{Error, Result};

use super::sqlite::now_ms;

/// Written inside the runtime directory; its presence requests a reset.
pub const RESET_MARKER_FILE_NAME: &str = "reset-runtime.requested";

/// Runtime directory for a SQLite URL, or `None` for in-memory databases.
fn runtime_dir(runtime_url: &str) -> Option<PathBuf> {
    let database = runtime_url
        .trim_start_matches("sqlite://")
        .trim_start_matches("sqlite:");
    let (filename, _query) = database.split_once('?').unwrap_or((database, ""));
    let path = Path::new(filename);
    if path == Path::new(":memory:") || filename.is_empty() {
        return None;
    }
    path.parent().map(Path::to_path_buf)
}

/// Writes the reset marker. The next launch moves the runtime directory aside.
pub async fn request_runtime_reset(runtime_url: &str) -> Result<bool> {
    let Some(directory) = runtime_dir(runtime_url) else {
        return Ok(false);
    };
    let marker = directory.join(RESET_MARKER_FILE_NAME);
    tokio::fs::write(&marker, now_ms().to_string())
        .await
        .map_err(|error| {
            Error::Store(format!(
                "cannot request a runtime reset at {}: {error}",
                marker.display()
            ))
        })?;
    Ok(true)
}

/// Applies a pending reset before the runtime database is opened.
///
/// Returns the directory the old runtime was moved to. The config directory is
/// a sibling, so it is never inside the moved tree.
pub(crate) async fn apply_pending_runtime_reset(runtime_url: &str) -> Result<Option<PathBuf>> {
    let Some(directory) = runtime_dir(runtime_url) else {
        return Ok(None);
    };
    let marker = directory.join(RESET_MARKER_FILE_NAME);
    if tokio::fs::metadata(&marker).await.is_err() {
        return Ok(None);
    }
    let metadata = tokio::fs::symlink_metadata(&directory).await?;
    if !metadata.is_dir() || metadata.file_type().is_symlink() {
        return Err(Error::Store(format!(
            "runtime directory {} must be a real directory, not a symlink",
            directory.display()
        )));
    }

    let parent = directory
        .parent()
        .ok_or_else(|| Error::Store("runtime directory has no parent".into()))?;
    let name = directory
        .file_name()
        .and_then(|name| name.to_str())
        .unwrap_or("runtime");
    let already = sorted_reset_directories(parent, name).await?;
    let mut index = 1_usize;
    let aside = loop {
        let candidate = parent.join(format!("{name}.reset-{}-{index}", now_ms()));
        if !candidate.exists() {
            break candidate;
        }
        index += 1;
    };
    if already > 0 {
        tracing::info!(
            previous = already,
            "previous runtime resets are already beside the current directory"
        );
    }

    tokio::fs::rename(&directory, &aside).await?;
    create_private_dir(&directory).await?;
    tracing::warn!(
        moved_to = %aside.display(),
        "runtime reset applied; config, credentials, rules, and plugins kept"
    );
    Ok(Some(aside))
}

async fn sorted_reset_directories(parent: &Path, name: &str) -> Result<usize> {
    let prefix = format!("{name}.reset-");
    let mut entries = tokio::fs::read_dir(parent).await?;
    let mut count = 0;
    while let Some(entry) = entries.next_entry().await? {
        if entry
            .file_name()
            .to_str()
            .is_some_and(|entry| entry.starts_with(&prefix))
        {
            count += 1;
        }
    }
    Ok(count)
}

async fn create_private_dir(path: &Path) -> Result<()> {
    #[cfg(unix)]
    {
        let mut builder = tokio::fs::DirBuilder::new();
        builder.mode(0o700);
        builder.create(path).await?;
    }
    #[cfg(not(unix))]
    {
        tokio::fs::create_dir(path).await?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn url(path: &Path) -> String {
        format!("sqlite://{}", path.display())
    }

    #[tokio::test]
    async fn a_pending_reset_moves_runtime_aside_and_preserves_config() {
        let root = tempfile::tempdir().unwrap();
        let config_dir = root.path().join("config");
        let runtime_dir = root.path().join("runtime");
        tokio::fs::create_dir_all(&config_dir).await.unwrap();
        tokio::fs::create_dir_all(runtime_dir.join("objects"))
            .await
            .unwrap();
        tokio::fs::write(config_dir.join("config.sqlite3"), b"config")
            .await
            .unwrap();
        tokio::fs::write(runtime_dir.join("runtime.sqlite3"), b"runtime")
            .await
            .unwrap();
        let runtime_url = url(&runtime_dir.join("runtime.sqlite3"));

        assert!(request_runtime_reset(&runtime_url).await.unwrap());
        let aside = apply_pending_runtime_reset(&runtime_url)
            .await
            .unwrap()
            .expect("a marker must trigger the reset");

        assert_eq!(
            std::fs::read(config_dir.join("config.sqlite3")).unwrap(),
            b"config"
        );
        assert!(!runtime_dir.join("runtime.sqlite3").exists());
        assert!(runtime_dir.is_dir());
        assert!(!runtime_dir.join(RESET_MARKER_FILE_NAME).exists());
        assert_eq!(
            std::fs::read(aside.join("runtime.sqlite3")).unwrap(),
            b"runtime"
        );
        assert!(apply_pending_runtime_reset(&runtime_url)
            .await
            .unwrap()
            .is_none());
    }

    #[tokio::test]
    async fn memory_databases_have_nothing_to_reset() {
        assert!(!request_runtime_reset("sqlite::memory:").await.unwrap());
        assert!(apply_pending_runtime_reset("sqlite::memory:")
            .await
            .unwrap()
            .is_none());
    }
}
