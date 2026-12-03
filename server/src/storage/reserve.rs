//! Emergency disk-space reserve file for graceful ENOSPC recovery.
//!
//! Keeps a small preallocated file under `storage-v1/runtime/` so that if the
//! filesystem hits ENOSPC mid-run, the runtime can delete the reserve file to
//! free enough space for SQLite to finish critical checkpoint / lease commits
//! before blocking new Runs until cleanup succeeds.
use std::path::{Path, PathBuf};

use crate::Result;

/// File name inside the runtime directory.
pub const EMERGENCY_RESERVE_FILE_NAME: &str = ".emergency-reserve";
/// Size of the emergency reserve (1 MiB): enough for WAL/checkpoint commits
/// without wasting disk on small installations.
pub const EMERGENCY_RESERVE_BYTES: usize = 1024 * 1024;

/// Path of the reserve file beside a SQLite runtime database.
pub fn reserve_path(database_path: &Path) -> Option<PathBuf> {
    if database_path.as_os_str().is_empty() {
        return None;
    }
    let parent = database_path.parent()?;
    if parent.as_os_str().is_empty() {
        return None;
    }
    Some(parent.join(EMERGENCY_RESERVE_FILE_NAME))
}

/// Ensures the emergency reserve file exists with the requested size.
///
/// Best-effort: if the filesystem is already too full to create the reserve,
/// logs a warning rather than preventing startup.
pub fn ensure_reserve(database_path: &Path, size_bytes: usize) -> bool {
    let Some(path) = reserve_path(database_path) else {
        return false;
    };
    if let Ok(meta) = std::fs::symlink_metadata(&path) {
        if meta.file_type().is_file() && meta.len() >= size_bytes as u64 {
            return true;
        }
    }
    let Some(parent) = path.parent() else {
        return false;
    };
    if std::fs::create_dir_all(parent).is_err() {
        return false;
    }
    let result = (|| -> std::io::Result<()> {
        let file = std::fs::OpenOptions::new()
            .create(true)
            .write(true)
            .truncate(true)
            .open(&path)?;
        file.set_len(size_bytes as u64)?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let _ = std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o600));
        }
        Ok(())
    })();
    match result {
        Ok(()) => true,
        Err(error) => {
            tracing::warn!(
                path = %path.display(),
                %error,
                "could not allocate emergency disk reserve"
            );
            let _ = std::fs::remove_file(&path);
            false
        }
    }
}

/// Releases the emergency reserve file to free disk space under ENOSPC.
///
/// Returns the number of bytes freed, or `0` if the reserve was absent or
/// already released.
pub fn release_reserve(database_path: &Path) -> Result<u64> {
    let Some(path) = reserve_path(database_path) else {
        return Ok(0);
    };
    let size = match std::fs::symlink_metadata(&path) {
        Ok(meta) if meta.file_type().is_file() => meta.len(),
        Ok(_) => return Ok(0),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(0),
        Err(error) => return Err(error.into()),
    };
    match std::fs::remove_file(&path) {
        Ok(()) => {
            tracing::warn!(
                freed_bytes = size,
                path = %path.display(),
                "released emergency disk reserve to complete critical writes"
            );
            Ok(size)
        }
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(0),
        Err(error) => Err(error.into()),
    }
}

/// Returns whether the reserve file is currently present on disk.
pub fn has_reserve(database_path: &Path) -> bool {
    reserve_path(database_path)
        .and_then(|path| std::fs::symlink_metadata(path).ok())
        .is_some_and(|meta| meta.file_type().is_file() && meta.len() > 0)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn emergency_reserve_allocates_and_releases_bytes() {
        let dir = tempfile::tempdir().unwrap();
        let db = dir.path().join("runtime.sqlite3");
        assert!(!has_reserve(&db));
        assert!(ensure_reserve(&db, 4096));
        assert!(has_reserve(&db));
        let freed = release_reserve(&db).unwrap();
        assert_eq!(freed, 4096);
        assert!(!has_reserve(&db));
        // Second release is idempotent.
        assert_eq!(release_reserve(&db).unwrap(), 0);
    }
}
