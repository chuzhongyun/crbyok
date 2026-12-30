//! Atomic file I/O and write-ahead journal helpers shared by lightweight client harnesses.
use std::{
    fs,
    io::Write,
    path::{Path, PathBuf},
};

use serde::{de::DeserializeOwned, Serialize};

use crate::{config, Error, Result};

pub(crate) fn journal_path(name: &str) -> Result<PathBuf> {
    Ok(config::managed_data_dir()?
        .join("harness-journals")
        .join(format!("{name}.json")))
}

pub(crate) fn read_optional_text(path: &Path) -> Result<Option<String>> {
    super::operation::read(path)
}
pub(super) fn read_disk(path: &Path) -> Result<Option<String>> {
    match fs::read_to_string(path) {
        Ok(text) => Ok(Some(text)),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(error) => Err(error.into()),
    }
}

pub(crate) fn read_journal<T: DeserializeOwned>(path: &Path) -> Result<Option<T>> {
    let Some(raw) = read_optional_text(path)? else {
        return Ok(None);
    };
    serde_json::from_str(&raw).map(Some).map_err(|error| {
        Error::Config(format!(
            "invalid harness journal {}: {error}",
            path.display()
        ))
    })
}

pub(crate) fn write_journal<T: Serialize>(path: &Path, value: &T) -> Result<()> {
    let text = serde_json::to_string_pretty(value)?;
    atomic_write_text(path, &text)
}

pub(crate) fn remove_if_exists(path: &Path) -> Result<()> {
    super::operation::stage(path, None)
}
pub(crate) fn atomic_write_text(path: &Path, text: &str) -> Result<()> {
    super::operation::stage(path, Some(text))
}
pub(super) fn replace(path: &Path, text: Option<&str>) -> Result<()> {
    if let Some(text) = text {
        prepare(path, text)?.persist(path).map_err(|e| e.error)?;
        return Ok(());
    }
    match fs::remove_file(path) {
        Ok(()) => Ok(()),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(error) => Err(error.into()),
    }
}

pub(super) fn prepare(path: &Path, text: &str) -> Result<tempfile::NamedTempFile> {
    if let Some(parent) = path.parent() {
        if !parent.as_os_str().is_empty() {
            fs::create_dir_all(parent)?;
        }
    }
    let parent = path
        .parent()
        .filter(|parent| !parent.as_os_str().is_empty())
        .unwrap_or_else(|| Path::new("."));
    let mut file = tempfile::NamedTempFile::new_in(parent)?;
    file.write_all(text.as_bytes())?;
    file.as_file().sync_all()?;
    Ok(file)
}
