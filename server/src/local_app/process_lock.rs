//! Prevents multiple server processes from sharing one data directory.
use std::{
    fs::{self, File, OpenOptions},
    path::Path,
};

use super::ca::regular_file_exists;
use crate::{Error, Result};

const LOCK_FILE: &str = "server.lock";

/// Hold this for the entire `App` lifetime, acquired before connecting the store.
pub(crate) struct ServerProcessLock {
    file: File,
}

impl Drop for ServerProcessLock {
    fn drop(&mut self) {
        // Another thread may have inherited the file description while spawning.
        let _ = self.file.unlock();
    }
}

impl ServerProcessLock {
    pub(crate) fn acquire(data_dir: &Path) -> Result<Self> {
        fs::create_dir_all(data_dir)?;
        let path = data_dir.join(LOCK_FILE);
        regular_file_exists(&path)?;
        let mut options = OpenOptions::new();
        options.read(true).write(true).create(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            options.mode(0o600);
        }
        let file = options.open(&path)?;
        file.try_lock().map_err(|error| {
            Error::Config(format!(
                "another CR BYOK server owns {} ({error}); stop it before starting another server",
                data_dir.display()
            ))
        })?;
        let lock = Self { file };
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            lock.file
                .set_permissions(fs::Permissions::from_mode(0o600))?;
        }
        Ok(lock)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn operating_system_lock_excludes_another_server_and_reuses_the_lock_file() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join(LOCK_FILE);

        let first = ServerProcessLock::acquire(directory.path()).unwrap();
        assert!(path.is_file());
        assert!(ServerProcessLock::acquire(directory.path()).is_err());

        drop(first);
        assert!(path.is_file());
        let second = ServerProcessLock::acquire(directory.path()).unwrap();
        assert!(ServerProcessLock::acquire(directory.path()).is_err());

        drop(second);
        assert!(ServerProcessLock::acquire(directory.path()).is_ok());
    }

    #[cfg(unix)]
    #[test]
    fn server_lock_releases_before_an_inherited_file_description_closes() {
        let directory = tempfile::tempdir().unwrap();
        let lock = ServerProcessLock::acquire(directory.path()).unwrap();
        let inherited = lock.file.try_clone().unwrap();

        drop(lock);
        let next = ServerProcessLock::acquire(directory.path()).unwrap();
        drop(inherited);
        assert!(ServerProcessLock::acquire(directory.path()).is_err());

        drop(next);
        assert!(ServerProcessLock::acquire(directory.path()).is_ok());
    }
}
