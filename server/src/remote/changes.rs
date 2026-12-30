//! Computes per-session file diffs and implements sandboxed Keep / Undo operations
//! backed by Cursor's `ConversationStateStructure.file_states_v2` initial snapshots.
use std::{
    collections::BTreeMap,
    path::{Component, Path, PathBuf},
};

use remote_protocol::{LinkFileChange, ReviewTarget};
use sha2::{Digest, Sha256};

use crate::cursor::remote_host::{history::build_unified_diff, HydratedFileState};

/// Normalizes a Cursor `file_states_v2` key (which may be absolute or workspace-relative)
/// into a safe workspace-relative POSIX path, rejecting any path that escapes `workspace_root`.
pub fn normalize_tracked_path(workspace_root: &Path, raw: &str) -> Option<(String, PathBuf)> {
    if raw.is_empty() {
        return None;
    }
    let root = std::fs::canonicalize(workspace_root).ok()?;
    let candidate = Path::new(raw);
    let rel: PathBuf = if candidate.is_absolute() {
        candidate
            .strip_prefix(&root)
            .or_else(|_| candidate.strip_prefix(workspace_root))
            .map(Path::to_path_buf)
            .ok()
            .or_else(|| {
                std::fs::canonicalize(candidate)
                    .ok()
                    .and_then(|c| c.strip_prefix(&root).ok().map(Path::to_path_buf))
            })?
    } else {
        candidate.to_path_buf()
    };

    for comp in rel.components() {
        if matches!(
            comp,
            Component::ParentDir | Component::RootDir | Component::Prefix(_)
        ) {
            return None;
        }
    }
    if rel.as_os_str().is_empty() {
        return None;
    }
    let full = root.join(&rel);
    let mut prefix = root;
    for part in rel.components() {
        prefix.push(part);
        match std::fs::symlink_metadata(&prefix) {
            Ok(meta) if meta.is_symlink() => return None,
            Err(e) if e.kind() != std::io::ErrorKind::NotFound => return None,
            _ => {}
        }
    }
    let rel_str = rel.to_string_lossy().replace('\\', "/");
    Some((rel_str, full))
}

// A relative Cursor key carries no root identity. Never pick a directory by
// existence: a missing file may itself be the change being reviewed.
fn tracked(roots: &[String], raw: &str) -> Option<(String, PathBuf)> {
    if let [only] = roots {
        return normalize_tracked_path(Path::new(only), raw);
    }
    if !Path::new(raw).is_absolute() {
        return None;
    }
    let root = roots
        .iter()
        .filter(|r| Path::new(raw).starts_with(r))
        .max_by_key(|r| r.len())?;
    let (rel, full) = normalize_tracked_path(Path::new(root), raw)?;
    let name = Path::new(root).join(rel).to_str()?.replace('\\', "/");
    Some((name, full))
}

pub type Files = BTreeMap<String, HydratedFileState>;
pub type Kept = BTreeMap<String, [u8; 32]>;
const DELETED: [u8; 32] = [0; 32];

fn read(path: &Path) -> std::io::Result<Option<Vec<u8>>> {
    match std::fs::read(path) {
        Ok(bytes) => Ok(Some(bytes)),
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(err) => Err(err),
    }
}

fn digest(data: Option<&[u8]>) -> [u8; 32] {
    data.map(|bytes| Sha256::digest(bytes).into())
        .unwrap_or(DELETED)
}

/// Rebase on the last confirmed version. An evicted CAS object cannot be restored.
pub async fn rebase(
    store: &crate::storage::Store,
    root: &[String],
    files: &mut Files,
    kept: &Kept,
) {
    if kept.is_empty() {
        return;
    }
    for (path, state) in files {
        let Some((rel, _)) = tracked(root, path) else {
            continue;
        };
        let Some(hash) = kept.get(&rel) else { continue };
        if *hash == DELETED {
            state.known = true;
            state.initial_bytes = None;
            continue;
        }
        if state.known && digest(state.initial_bytes.as_deref()) == *hash {
            continue;
        }
        let Ok(id) = crate::storage::BlobId::from_bytes(hash) else {
            continue;
        };
        state.initial_bytes = store
            .get_blob(&id)
            .await
            .ok()
            .flatten()
            .filter(|bytes| digest(Some(bytes)) == *hash);
        state.known = state.initial_bytes.is_some();
    }
}

fn revision(path: &Path, state: &HydratedFileState, current: Option<&[u8]>) -> String {
    let mut h = Sha256::new();
    h.update(path.as_os_str().as_encoded_bytes());
    h.update([u8::from(state.known)]);
    h.update(digest(state.initial_bytes.as_deref()));
    h.update(digest(current));
    h.update(state.content_blob_id.as_deref().unwrap_or_default());
    hex::encode(h.finalize())
}

pub fn compute_session_file_changes(
    root: &[String],
    files: &Files,
    kept: &Kept,
) -> Vec<LinkFileChange> {
    let mut out = BTreeMap::new();
    for (path, state) in files {
        let Some((rel, full)) = tracked(root, path) else {
            if root.len() > 1
                && !Path::new(path).is_absolute()
                && Path::new(path)
                    .components()
                    .all(|part| matches!(part, Component::Normal(_) | Component::CurDir))
            {
                // A relative key could be a deletion in any root. Keep it visible but read-only.
                out.insert(
                    path.clone(),
                    LinkFileChange {
                        path: path.clone(),
                        revision: String::new(),
                        restorable: false,
                        kept_base: false,
                        matches_cursor: false,
                        kind: "unknown".into(),
                        added_lines: 0,
                        removed_lines: 0,
                        diff: String::new(),
                    },
                );
            }
            continue;
        };
        let contents = read(&full);
        let current = contents.as_ref().ok().and_then(Option::as_deref);
        let original = state.initial_bytes.as_deref();
        let base = kept.get(&rel);
        if contents.is_ok()
            && (base == Some(&digest(current)) || (state.known && original == current))
        {
            continue;
        }
        let matches_cursor = state.content_blob_id.as_deref() == Some(digest(current).as_slice());
        let restorable = contents.is_ok()
            && state.known
            && base.is_none_or(|v| *v == digest(original))
            && (state.content_blob_id.is_none() || matches_cursor);
        // A readable file can be accepted even when the original is missing.
        // Never treat a failed read or an unverified deletion as an empty file.
        let revision = if restorable || current.is_some() {
            revision(&full, state, current)
        } else {
            String::new()
        };
        let (added_lines, removed_lines, diff) = if restorable {
            build_unified_diff(
                &rel,
                &String::from_utf8_lossy(original.unwrap_or_default()),
                &String::from_utf8_lossy(current.unwrap_or_default()),
            )
        } else {
            (0, 0, String::new())
        };
        let kind = if !restorable {
            "unknown"
        } else if current.is_none() {
            "deleted"
        } else if original.is_none() {
            "added"
        } else {
            "modified"
        };
        out.insert(
            rel.clone(),
            LinkFileChange {
                path: rel,
                kind: kind.into(),
                revision,
                restorable,
                kept_base: base.is_some(),
                matches_cursor: restorable && current.is_some() && matches_cursor,
                added_lines,
                removed_lines,
                diff,
            },
        );
    }
    out.into_values().collect()
}

/// Only act on the exact rows the phone confirmed. Re-read each file at execution time.
pub fn review(
    root: &[String],
    files: &mut Files,
    kept: &mut Kept,
    visible: &[LinkFileChange],
    targets: &[ReviewTarget],
    undo: bool,
) -> (Vec<String>, Vec<Vec<u8>>) {
    let mut conflicts = vec![];
    let mut snapshots = vec![];
    for target in targets {
        let mut apply = || -> std::io::Result<()> {
            let invalid = || std::io::Error::other("stale review");
            let row = visible
                .iter()
                .find(|v| {
                    v.path == target.path
                        && !v.revision.is_empty()
                        && v.revision == target.revision
                        && (!undo || v.restorable)
                })
                .ok_or_else(invalid)?;
            let (raw, state) = files
                .iter_mut()
                .find(|(key, _)| tracked(root, key).is_some_and(|(rel, _)| rel == row.path))
                .ok_or_else(invalid)?;
            let (rel, path) = tracked(root, raw).ok_or_else(invalid)?;
            let bytes = read(&path)?;
            if revision(&path, state, bytes.as_deref()) != row.revision
                || (state.known && state.initial_bytes == bytes)
                || (!row.restorable && bytes.is_none())
                || (undo
                    && (!state.known
                        || kept
                            .get(&rel)
                            .is_some_and(|v| *v != digest(state.initial_bytes.as_deref()))))
            {
                return Err(invalid());
            }
            if undo {
                match &state.initial_bytes {
                    Some(original) => {
                        if let Some(parent) = path.parent() {
                            std::fs::create_dir_all(parent)?;
                        }
                        std::fs::write(path, original)?;
                    }
                    None => std::fs::remove_file(path)?,
                }
            } else {
                kept.insert(rel, digest(bytes.as_deref()));
                if let Some(data) = &bytes {
                    snapshots.push(data.clone());
                }
                state.known = true;
                state.initial_bytes = bytes;
            }
            Ok(())
        };
        if apply().is_err() {
            conflicts.push(target.path.clone());
        }
    }
    (conflicts, snapshots)
}

#[cfg(test)]
mod tests {
    use super::*;
    fn targets(rows: &[LinkFileChange]) -> Vec<ReviewTarget> {
        rows.iter()
            .map(|r| ReviewTarget {
                path: r.path.clone(),
                revision: r.revision.clone(),
            })
            .collect()
    }
    fn file(initial: Option<&str>) -> HydratedFileState {
        HydratedFileState {
            known: true,
            initial_bytes: initial.map(|x| x.as_bytes().to_vec()),
            content_blob_id: None,
        }
    }
    #[cfg(unix)]
    #[test]
    fn review_does_not_trim_distinct_file_names() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        let roots = &[root.display().to_string()];
        std::fs::write(root.join("a"), "untouched").unwrap();
        std::fs::write(root.join("a "), "added").unwrap();
        let mut files = Files::from([("a ".into(), file(None))]);
        let mut kept = Kept::new();
        let rows = compute_session_file_changes(roots, &files, &kept);
        assert_eq!(rows[0].path, "a ");
        assert!(
            review(roots, &mut files, &mut kept, &rows, &targets(&rows), true)
                .0
                .is_empty()
        );
        assert_eq!(std::fs::read(root.join("a")).unwrap(), b"untouched");
        assert!(!root.join("a ").exists());
    }

    #[test]
    fn review_is_limited_to_preview_and_rebases_on_keep() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        let roots = &[root.display().to_string()];
        let (a, b) = (root.join("a"), root.join("b"));
        std::fs::write(&a, "new").unwrap();
        std::fs::write(&b, "new").unwrap();
        let mut files = Files::from([
            ("a".into(), file(Some("old"))),
            ("b".into(), file(None)),
            ("../outside".into(), file(Some("x"))),
        ]);
        let mut kept = Kept::new();
        let rows = compute_session_file_changes(roots, &files, &kept);
        assert_eq!(rows.len(), 2);
        review(
            roots,
            &mut files,
            &mut kept,
            &rows,
            &targets(&rows[..1]),
            false,
        );
        let rows = compute_session_file_changes(roots, &files, &kept);
        assert_eq!(rows.len(), 1);
        review(roots, &mut files, &mut kept, &rows, &[], true);
        assert!(b.exists());
        review(roots, &mut files, &mut kept, &rows, &targets(&rows), true);
        assert!(!b.exists());
        assert_eq!(std::fs::read_to_string(&a).unwrap(), "new");
        std::fs::write(&a, "agent2").unwrap();
        let rows = compute_session_file_changes(roots, &files, &kept);
        std::fs::write(&a, "desktop").unwrap();
        assert_eq!(
            review(roots, &mut files, &mut kept, &rows, &targets(&rows), true).0,
            ["a"]
        );
        assert_eq!(std::fs::read_to_string(&a).unwrap(), "desktop");
        let rows = compute_session_file_changes(roots, &files, &kept);
        review(roots, &mut files, &mut kept, &rows, &targets(&rows), true);
        assert_eq!(std::fs::read_to_string(&a).unwrap(), "new");
        std::fs::remove_file(&a).unwrap();
        let rows = compute_session_file_changes(roots, &files, &kept);
        review(roots, &mut files, &mut kept, &rows, &targets(&rows), false);
        assert!(compute_session_file_changes(roots, &files, &kept).is_empty());
        std::fs::write(&a, "again").unwrap();
        assert_eq!(
            compute_session_file_changes(roots, &files, &kept)[0].kind,
            "added"
        );
    }
    #[tokio::test]
    async fn kept_content_survives_rehydration_and_missing_cas_is_read_only() {
        let store = crate::storage::Store::connect_with_vault(
            "sqlite::memory:",
            std::sync::Arc::new(crate::secrets::MemoryVault::default()),
        )
        .await
        .unwrap();
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        let roots = &[root.display().to_string()];
        let path = root.join("x");
        std::fs::write(&path, "later").unwrap();
        let hash = digest(Some(b"kept"));
        let mut kept = Kept::from([("x".into(), hash)]);
        let mut files = Files::from([("x".into(), file(Some("initial")))]);
        rebase(&store, roots, &mut files, &kept).await;
        assert!(!compute_session_file_changes(roots, &files, &kept)[0].restorable);
        store.put_blob(b"kept").await.unwrap();
        rebase(&store, roots, &mut files, &kept).await;
        files.get_mut("x").unwrap().content_blob_id = Some(digest(Some(b"later")).to_vec());
        let rows = compute_session_file_changes(roots, &files, &kept);
        assert!(rows[0].kept_base && rows[0].matches_cursor);
        assert!(
            review(roots, &mut files, &mut kept, &rows, &targets(&rows), true)
                .0
                .is_empty()
        );
        assert_eq!(std::fs::read(path).unwrap(), b"kept");
    }

    #[test]
    fn same_name_in_two_roots_has_distinct_review_and_restore_targets() {
        let dir = tempfile::tempdir().unwrap();
        let roots = ["left", "right"].map(|n| dir.path().join(n).display().to_string());
        let mut files = Files::new();
        for r in &roots {
            std::fs::create_dir(r).unwrap();
            let name = format!("{r}/same.txt");
            std::fs::write(&name, "new").unwrap();
            files.insert(name, file(Some("old")));
        }
        assert!(tracked(&roots, "same.txt").is_none());
        let ambiguous = Files::from([("same.txt".to_owned(), file(None))]);
        let blocked = compute_session_file_changes(&roots, &ambiguous, &Kept::new());
        assert_eq!(blocked.len(), 1);
        assert!(!blocked[0].restorable);
        let mut kept = Kept::new();
        let rows = compute_session_file_changes(&roots, &files, &kept);
        assert_eq!(rows.len(), 2);
        assert_ne!(rows[0].revision, rows[1].revision);
        review(
            &roots,
            &mut files,
            &mut kept,
            &rows,
            &targets(&rows[1..]),
            true,
        );
        assert_eq!(std::fs::read(&rows[0].path).unwrap(), b"new");
        assert_eq!(std::fs::read(&rows[1].path).unwrap(), b"old");
    }

    #[test]
    fn missing_original_allows_only_manual_keep_of_the_displayed_bytes() {
        let dir = tempfile::tempdir().unwrap();
        let roots = [dir.path().display().to_string()];
        let path = dir.path().join("index.html");
        std::fs::write(&path, "shown").unwrap();
        let mut files = Files::from([(
            "index.html".into(),
            HydratedFileState {
                known: false,
                initial_bytes: None,
                content_blob_id: Some(digest(Some(b"shown")).to_vec()),
            },
        )]);
        let mut kept = Kept::new();
        let rows = compute_session_file_changes(&roots, &files, &kept);
        assert!(!rows[0].restorable && !rows[0].matches_cursor);
        let target = targets(&rows);
        assert_eq!(
            review(&roots, &mut files, &mut kept, &rows, &target, true).0,
            ["index.html"]
        );
        std::fs::write(&path, "later").unwrap();
        assert_eq!(
            review(&roots, &mut files, &mut kept, &rows, &target, false).0,
            ["index.html"]
        );
        assert!(kept.is_empty());
        let fresh = compute_session_file_changes(&roots, &files, &kept);
        let (conflicts, snapshots) = review(
            &roots,
            &mut files,
            &mut kept,
            &fresh,
            &targets(&fresh),
            false,
        );
        assert!(conflicts.is_empty());
        assert_eq!(snapshots, [b"later".to_vec()]);
        assert!(compute_session_file_changes(&roots, &files, &kept).is_empty());
        std::fs::write(&path, "next edit").unwrap();
        files.get_mut("index.html").unwrap().content_blob_id =
            Some(digest(Some(b"next edit")).to_vec());
        let next = compute_session_file_changes(&roots, &files, &kept);
        assert!(next[0].restorable && next[0].kept_base);
        assert!(
            review(&roots, &mut files, &mut kept, &next, &targets(&next), true)
                .0
                .is_empty()
        );
        assert_eq!(std::fs::read(path).unwrap(), b"later");
    }

    #[test]
    fn unverified_deletion_or_failed_read_has_no_actionable_revision() {
        let dir = tempfile::tempdir().unwrap();
        let roots = [dir.path().display().to_string()];
        let mut state = file(None);
        state.known = false;
        let mut files = Files::from([("x".into(), state)]);
        let mut kept = Kept::new();
        for _ in 0..2 {
            let rows = compute_session_file_changes(&roots, &files, &kept);
            assert!(rows[0].revision.is_empty() && !rows[0].restorable);
            assert_eq!(
                review(&roots, &mut files, &mut kept, &rows, &targets(&rows), false).0,
                ["x"]
            );
            std::fs::create_dir_all(dir.path().join("x")).unwrap();
        }
    }

    #[test]
    fn external_edit_before_preview_prevents_undo_of_a_new_file() {
        let dir = tempfile::tempdir().unwrap();
        let roots = [dir.path().display().to_string()];
        let path = dir.path().join("x");
        let mut state = file(None);
        state.content_blob_id = Some(digest(Some(b"agent")).to_vec());
        let mut files = Files::from([("x".into(), state)]);
        let mut kept = Kept::new();
        std::fs::write(&path, "desktop").unwrap();
        let rows = compute_session_file_changes(&roots, &files, &kept);
        assert!(!rows[0].restorable && !rows[0].matches_cursor);
        assert_eq!(
            review(&roots, &mut files, &mut kept, &rows, &targets(&rows), true).0,
            ["x"]
        );
        assert_eq!(std::fs::read(path).unwrap(), b"desktop");
    }

    #[test]
    fn unknown_original_is_never_deleted() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        let roots = &[root.display().to_string()];
        std::fs::write(root.join("x"), "safe").unwrap();
        let mut files = Files::from([(
            "x".into(),
            HydratedFileState {
                known: false,
                ..file(None)
            },
        )]);
        let mut kept = Kept::new();
        let rows = compute_session_file_changes(roots, &files, &kept);
        assert!(!rows[0].restorable);
        assert_eq!(
            review(roots, &mut files, &mut kept, &rows, &targets(&rows), true).0,
            ["x"]
        );
        assert!(root.join("x").exists());
    }
}
