//! A per-client write set. Journal helpers see staged content during synchronous
//! rendering only. No client file is touched until every renderer has succeeded.
use super::{journal, *};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::{
    cell::RefCell,
    path::{Path, PathBuf},
};
use tokio::sync::{Mutex, MutexGuard};

#[derive(Serialize, Deserialize)]
pub(super) enum Target {
    Codex(CodexHarnessSettings),
    Code(ClaudeCodeHarnessSettings),
    Desktop(ClaudeDesktopHarnessSettings),
    Grok(GrokCliHarnessSettings),
}
impl Target {
    async fn save(self, store: &Store) -> Result<()> {
        match self {
            Self::Codex(v) => {
                store.set_codex_harness_settings(v).await?;
            }
            Self::Code(v) => {
                store.set_claude_code_harness_settings(v).await?;
            }
            Self::Desktop(v) => {
                store.set_claude_desktop_harness_settings(v).await?;
            }
            Self::Grok(v) => {
                store.set_grok_cli_harness_settings(v).await?;
            }
        }
        Ok(())
    }
}

#[derive(Serialize, Deserialize)]
struct Change {
    path: PathBuf,
    before: Option<[u8; 32]>,
    after: Option<String>,
}
impl Change {
    fn needs_write(&self) -> Result<bool> {
        let current = journal::read_disk(&self.path)?;
        if current == self.after {
            return Ok(false);
        }
        if digest(current.as_deref()) != self.before {
            return Err(Error::Config(format!(
                "external change during takeover: {}",
                self.path.display()
            )));
        }
        Ok(true)
    }
}
fn digest(s: Option<&str>) -> Option<[u8; 32]> {
    s.map(|v| Sha256::digest(v).into())
}
#[derive(Default)]
struct Draft {
    reads: std::collections::BTreeMap<PathBuf, Option<String>>,
    changes: Vec<Change>,
}
tokio::task_local! {static DRAFT: RefCell<Draft>;}
pub(super) fn read(path: &Path) -> Result<Option<String>> {
    DRAFT
        .try_with(|draft| {
            let mut draft = draft.borrow_mut();
            if let Some(change) = draft.changes.iter().find(|c| c.path == path) {
                return Ok(change.after.clone());
            }
            if let Some(s) = draft.reads.get(path) {
                return Ok(s.clone());
            }
            let s = journal::read_disk(path)?;
            draft.reads.insert(path.to_owned(), s.clone());
            Ok(s)
        })
        .unwrap_or_else(|_| journal::read_disk(path))
}
pub(super) fn stage(path: &Path, text: Option<&str>) -> Result<()> {
    DRAFT
        .try_with(|draft| {
            let before = digest(read(path)?.as_deref());
            let mut d = draft.borrow_mut();
            if let Some(change) = d.changes.iter_mut().find(|c| c.path == path) {
                change.after = text.map(str::to_owned);
            } else {
                d.changes.push(Change {
                    path: path.into(),
                    before,
                    after: text.map(str::to_owned),
                })
            }
            Ok(())
        })
        .unwrap_or_else(|_| journal::replace(path, text))
}

#[derive(Serialize, Deserialize)]
struct Pending {
    target: Option<Target>,
    changes: Vec<Change>,
}
impl Pending {
    /// Prepare every replacement before the first rename. A pending record is
    /// the durable decision to publish. Drafts that never reach it are discarded.
    fn publish(&self, record: Option<&Path>) -> Result<()> {
        let mut prepared = Vec::new();
        for change in &self.changes {
            if !change.needs_write()? {
                continue;
            }
            let file = change
                .after
                .as_deref()
                .map(|text| journal::prepare(&change.path, text))
                .transpose()?;
            prepared.push((change, file));
        }
        if let Some(path) = record {
            journal::write_journal(path, self)?;
        }
        for (change, file) in prepared {
            if !change.needs_write()? {
                continue;
            }
            if let Some(temp) = file {
                temp.persist(&change.path).map_err(|e| e.error)?;
            } else {
                journal::replace(&change.path, None)?;
            }
        }
        Ok(())
    }
    async fn finish(self, store: &Store, path: &Path) -> Result<()> {
        if let Some(t) = self.target {
            t.save(store).await?;
        }
        journal::remove_if_exists(path)
    }
}

pub(super) struct Operation {
    _guard: MutexGuard<'static, ()>,
    store: Store,
    path: PathBuf,
}
impl Operation {
    pub(super) async fn begin(store: &Store, id: &str) -> Result<Self> {
        static LOCKS: [Mutex<()>; 4] = [const { Mutex::const_new(()) }; 4];
        let index = match id {
            CODEX_HARNESS_ID => 0,
            CLAUDE_CODE_HARNESS_ID => 1,
            CLAUDE_DESKTOP_HARNESS_ID => 2,
            GROK_CLI_HARNESS_ID => 3,
            _ => unreachable!(),
        };
        let op = Self {
            _guard: LOCKS[index].lock().await,
            store: store.clone(),
            path: journal::journal_path(&format!("{id}-pending"))?,
        };
        if let Some(p) = journal::read_journal::<Pending>(&op.path)? {
            p.publish(None)?;
            p.finish(store, &op.path).await?;
        }
        Ok(op)
    }

    pub(super) async fn commit<T: Send + 'static>(
        self,
        target: Option<Target>,
        render: impl Fn() -> Result<T> + Send + 'static,
    ) -> Result<T> {
        // Keep the guard in the worker even if the control request is dropped.
        let (op, pending, result) = tokio::task::spawn_blocking(move || {
            for _ in 0..3 {
                let (result, mut draft) =
                    DRAFT.sync_scope(RefCell::default(), || (render(), DRAFT.with(|d| d.take())));
                let result = result?;
                draft
                    .changes
                    .retain(|c| digest(c.after.as_deref()) != c.before);
                let mut stale = false;
                for (path, before) in &draft.reads {
                    if journal::read_disk(path)? != *before {
                        stale = true;
                        break;
                    }
                }
                if stale {
                    continue;
                }
                let pending = Pending {
                    target,
                    changes: draft.changes,
                };
                if !pending.changes.is_empty() {
                    pending.publish(Some(&self.path))?;
                }
                return Ok((self, pending, result));
            }
            Err(Error::Config(
                "client configuration changed during takeover".into(),
            ))
        })
        .await
        .map_err(|e| Error::Store(e.to_string()))??;
        pending.finish(&op.store, &op.path).await?;
        Ok(result)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn rendering_never_leaks_uncommitted_changes() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("user");
        std::fs::write(&path, "original").unwrap();
        let draft = DRAFT.sync_scope(RefCell::default(), || {
            journal::atomic_write_text(&path, "first").unwrap();
            assert_eq!(
                journal::read_optional_text(&path).unwrap().unwrap(),
                "first"
            );
            journal::atomic_write_text(&path, "original").unwrap();
            DRAFT.with(|d| d.take())
        });
        assert_eq!(draft.changes.len(), 1);
        assert_eq!(draft.changes[0].before, digest(Some("original")));
        assert_eq!(journal::read_disk(&path).unwrap().unwrap(), "original");
    }

    #[test]
    fn interrupted_publish_is_idempotent_and_stops_on_external_edit() {
        let dir = tempfile::tempdir().unwrap();
        for count in 0..=3 {
            let pending = Pending {
                target: None,
                changes: (0..3)
                    .map(|i| {
                        let path = dir.path().join(i.to_string());
                        std::fs::write(&path, if i < count { "new" } else { "old" }).unwrap();
                        Change {
                            path,
                            before: digest(Some("old")),
                            after: Some("new".into()),
                        }
                    })
                    .collect(),
            };
            pending.publish(None).unwrap();
            pending.publish(None).unwrap();
            assert!(pending
                .changes
                .iter()
                .all(|c| journal::read_disk(&c.path).unwrap() == c.after));
            let path = &pending.changes[1].path;
            std::fs::write(path, "external").unwrap();
            assert!(pending.publish(None).is_err());
            assert_eq!(std::fs::read_to_string(path).unwrap(), "external");
        }
    }
}
