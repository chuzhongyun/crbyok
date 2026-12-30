//! Path-jailed workspace file browsing, safe file/image reading, and Git diff retrieval.
//! Every request is verified against the set of workspaces currently open in Cursor.
use std::{
    path::{Component, Path, PathBuf},
    process::Stdio,
};

use base64::{engine::general_purpose::STANDARD, Engine};
use remote_protocol::{LinkFileEntry, LinkGitDiff};
use tokio::process::Command;

use crate::{Error, Result};

const MAX_TEXT_READ_BYTES: usize = 512 * 1024;
const MAX_IMAGE_READ_BYTES: usize = 8 * 1024 * 1024;
const MAX_DIFF_BYTES: usize = 512 * 1024;
const MAX_DIR_ENTRIES: usize = 500;

#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PathReference {
    workspace: String,
    path: String,
}

/// The mobile picker sends an explicit root and relative path. Only send the
/// resolved path in the user message. This action does not upload file contents.
pub fn insert_paths(
    text: &str,
    roots: &[String],
    references: Vec<PathReference>,
) -> Result<String> {
    if references.len() > 16 {
        return Err(Error::Config("too many file references".into()));
    }
    let mut lines = Vec::new();
    for item in references {
        let (_, full) = resolve_jailed_path(roots, &item.workspace, &item.path)?;
        if !full.is_file()
            || !full
                .to_str()
                .is_some_and(|s| !s.chars().any(char::is_control))
        {
            return Err(Error::Config("file unavailable".into()));
        }
        lines.push(format!("@{}", serde_json::to_string(&full)?));
    }
    if !text.is_empty() {
        lines.push(text.into());
    }
    Ok(lines.join("\n"))
}

/// Resolves `relative` strictly inside one of the `allowed_workspaces` roots.
pub fn resolve_jailed_path(
    allowed_workspaces: &[String],
    workspace: &str,
    relative: &str,
) -> Result<(PathBuf, PathBuf)> {
    let root_raw = allowed_workspaces
        .iter()
        .find(|w| w.as_str() == workspace)
        .ok_or_else(|| Error::Config(format!("workspace is not open in Cursor: {workspace}")))?;
    let root = std::fs::canonicalize(root_raw)
        .map_err(|error| Error::Config(format!("cannot access workspace root: {error}")))?;

    let rel_path = Path::new(relative);
    if rel_path.is_absolute() {
        return Err(Error::Config(
            "absolute paths are not allowed inside workspace requests".into(),
        ));
    }
    for comp in rel_path.components() {
        if matches!(
            comp,
            Component::ParentDir | Component::RootDir | Component::Prefix(_)
        ) {
            return Err(Error::Config(
                "path traversal outside workspace is forbidden".into(),
            ));
        }
    }

    let joined = if relative.is_empty() || relative == "." {
        root.clone()
    } else {
        root.join(rel_path)
    };
    let resolved = std::fs::canonicalize(&joined)
        .map_err(|error| Error::Config(format!("path not found: {error}")))?;
    if !resolved.starts_with(&root) {
        return Err(Error::Config(
            "resolved symlink escapes workspace boundary".into(),
        ));
    }
    Ok((root, resolved))
}

pub async fn list_files(
    allowed_workspaces: Vec<String>,
    workspace: String,
    relative: String,
) -> Result<Vec<LinkFileEntry>> {
    tokio::task::spawn_blocking(move || {
        let (root, dir) = resolve_jailed_path(&allowed_workspaces, &workspace, &relative)?;
        if !dir.is_dir() {
            return Err(Error::Config("target path is not a directory".into()));
        }
        let mut entries = Vec::new();
        for item in std::fs::read_dir(&dir)? {
            if entries.len() >= MAX_DIR_ENTRIES {
                break;
            }
            let Ok(entry) = item else { continue };
            let name = entry.file_name().to_string_lossy().into_owned();
            if name == ".git" || name == "node_modules" || name == "target" {
                continue;
            }
            let Ok(meta) = entry.metadata() else {
                continue;
            };
            let full = entry.path();
            let rel = full
                .strip_prefix(&root)
                .unwrap_or(&full)
                .to_string_lossy()
                .replace('\\', "/");
            entries.push(LinkFileEntry {
                path: rel,
                name,
                is_dir: meta.is_dir(),
                size_bytes: if meta.is_dir() { 0 } else { meta.len() },
            });
        }
        entries.sort_by(|a, b| b.is_dir.cmp(&a.is_dir).then_with(|| a.name.cmp(&b.name)));
        Ok(entries)
    })
    .await
    .map_err(|error| Error::Store(format!("list_files task failed: {error}")))?
}

#[derive(Clone, Debug, serde::Serialize)]
pub struct WorkspaceTextFile {
    pub path: String,
    pub content: String,
    pub truncated: bool,
    pub size_bytes: u64,
}

pub async fn read_text_file(
    allowed_workspaces: Vec<String>,
    workspace: String,
    relative: String,
) -> Result<WorkspaceTextFile> {
    tokio::task::spawn_blocking(move || {
        let (_root, target) = resolve_jailed_path(&allowed_workspaces, &workspace, &relative)?;
        let meta = std::fs::metadata(&target)?;
        if !meta.is_file() {
            return Err(Error::Config("target path is not a file".into()));
        }
        let raw = std::fs::read(&target)?;
        let truncated = raw.len() > MAX_TEXT_READ_BYTES;
        let slice = &raw[..raw.len().min(MAX_TEXT_READ_BYTES)];
        if slice.contains(&0) {
            return Err(Error::Config(
                "binary files cannot be previewed as text".into(),
            ));
        }
        let content = String::from_utf8_lossy(slice).into_owned();
        Ok(WorkspaceTextFile {
            path: relative,
            content,
            truncated,
            size_bytes: meta.len(),
        })
    })
    .await
    .map_err(|error| Error::Store(format!("read_text_file task failed: {error}")))?
}

#[derive(Clone, Debug, serde::Serialize)]
pub struct WorkspaceImageFile {
    pub path: String,
    pub mime_type: String,
    pub data_b64: Option<String>,
    pub too_large: bool,
    pub size_bytes: u64,
}

pub async fn read_image_file(
    allowed_workspaces: Vec<String>,
    workspace: String,
    relative: String,
) -> Result<WorkspaceImageFile> {
    tokio::task::spawn_blocking(move || {
        let (_root, target) = resolve_jailed_path(&allowed_workspaces, &workspace, &relative)?;
        let meta = std::fs::metadata(&target)?;
        if !meta.is_file() {
            return Err(Error::Config("target path is not a file".into()));
        }
        let ext = target
            .extension()
            .and_then(|e| e.to_str())
            .map(|e| e.to_ascii_lowercase())
            .unwrap_or_default();
        let mime_type = match ext.as_str() {
            "png" => "image/png",
            "jpg" | "jpeg" => "image/jpeg",
            "gif" => "image/gif",
            "webp" => "image/webp",
            _ => {
                return Err(Error::Config(
                    "only png, jpeg, gif, and webp images are supported".into(),
                ));
            }
        }
        .to_owned();
        if meta.len() as usize > MAX_IMAGE_READ_BYTES {
            return Ok(WorkspaceImageFile {
                path: relative,
                mime_type,
                data_b64: None,
                too_large: true,
                size_bytes: meta.len(),
            });
        }
        let raw = std::fs::read(&target)?;
        Ok(WorkspaceImageFile {
            path: relative,
            mime_type,
            data_b64: Some(STANDARD.encode(raw)),
            too_large: false,
            size_bytes: meta.len(),
        })
    })
    .await
    .map_err(|error| Error::Store(format!("read_image_file task failed: {error}")))?
}

pub async fn git_diff(
    allowed_workspaces: Vec<String>,
    workspace: String,
    file_path: Option<String>,
) -> Result<LinkGitDiff> {
    let (root, _) = resolve_jailed_path(&allowed_workspaces, &workspace, "")?;
    if let Some(ref rel) = file_path {
        if !rel.trim().is_empty() {
            let _ = resolve_jailed_path(&allowed_workspaces, &workspace, rel)?;
        }
    }

    let branch = run_git(&root, &["rev-parse", "--abbrev-ref", "HEAD"])
        .await
        .unwrap_or_default()
        .trim()
        .to_owned();

    let status_out = run_git(&root, &["status", "--porcelain=v1"])
        .await
        .unwrap_or_default();
    let status_lines = status_out
        .lines()
        .map(str::to_owned)
        .filter(|l| !l.trim().is_empty())
        .take(300)
        .collect::<Vec<_>>();

    let mut diff_args = vec!["diff", "--no-color"];
    let cleaned_path = file_path
        .as_deref()
        .map(str::trim)
        .filter(|p| !p.is_empty());
    if let Some(path) = cleaned_path {
        diff_args.push("--");
        diff_args.push(path);
    }
    let raw_diff = run_git(&root, &diff_args).await.unwrap_or_default();
    let truncated = raw_diff.len() > MAX_DIFF_BYTES;
    let diff = if truncated {
        let mut end = MAX_DIFF_BYTES;
        while end > 0 && !raw_diff.is_char_boundary(end) {
            end -= 1;
        }
        raw_diff[..end].to_owned()
    } else {
        raw_diff
    };

    Ok(LinkGitDiff {
        workspace_path: workspace,
        branch,
        status_lines,
        diff,
        truncated,
    })
}

async fn run_git(cwd: &Path, args: &[&str]) -> Result<String> {
    let output = Command::new("git")
        .args(args)
        .current_dir(cwd)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .output()
        .await?;
    if !output.status.success() {
        return Err(Error::Config(
            String::from_utf8_lossy(&output.stderr).trim().to_owned(),
        ));
    }
    Ok(String::from_utf8_lossy(&output.stdout).into_owned())
}

/// Performs a bounded fuzzy filename/path search inside a jailed workspace root.
pub async fn search_files(
    allowed_workspaces: Vec<String>,
    workspace: String,
    query: String,
) -> Result<Vec<LinkFileEntry>> {
    tokio::task::spawn_blocking(move || {
        let (root, _) = resolve_jailed_path(&allowed_workspaces, &workspace, "")?;
        let needle = query.trim().to_ascii_lowercase();
        let mut stack = vec![root.clone()];
        let mut scanned = 0usize;
        const MAX_SCANNED: usize = 8_000;
        const MAX_RESULTS: usize = 60;
        let mut matches: Vec<(u8, LinkFileEntry)> = Vec::new();

        while let Some(dir) = stack.pop() {
            if scanned >= MAX_SCANNED {
                break;
            }
            let Ok(read) = std::fs::read_dir(&dir) else {
                continue;
            };
            for item in read {
                if scanned >= MAX_SCANNED {
                    break;
                }
                scanned += 1;
                let Ok(entry) = item else { continue };
                let name = entry.file_name().to_string_lossy().into_owned();
                if matches!(
                    name.as_str(),
                    ".git" | "node_modules" | "target" | ".next" | "dist" | "build" | ".venv"
                ) {
                    continue;
                }
                let Ok(meta) = entry.metadata() else {
                    continue;
                };
                let full = entry.path();
                if meta.is_dir() {
                    stack.push(full);
                    continue;
                }
                let rel = full
                    .strip_prefix(&root)
                    .unwrap_or(&full)
                    .to_string_lossy()
                    .replace('\\', "/");
                let name_lc = name.to_ascii_lowercase();
                let rel_lc = rel.to_ascii_lowercase();
                let rank = if needle.is_empty() {
                    Some(2)
                } else if name_lc == needle {
                    Some(0)
                } else if name_lc.starts_with(&needle) {
                    Some(1)
                } else if name_lc.contains(&needle) {
                    Some(2)
                } else if rel_lc.contains(&needle) {
                    Some(3)
                } else {
                    None
                };
                if let Some(r) = rank {
                    matches.push((
                        r,
                        LinkFileEntry {
                            path: rel,
                            name,
                            is_dir: false,
                            size_bytes: meta.len(),
                        },
                    ));
                }
            }
        }
        matches.sort_by(|a, b| a.0.cmp(&b.0).then_with(|| a.1.path.cmp(&b.1.path)));
        matches.truncate(MAX_RESULTS);
        Ok(matches.into_iter().map(|(_, e)| e).collect())
    })
    .await
    .map_err(|error| Error::Store(format!("search_files task failed: {error}")))?
}

/// Launches or brings the desktop Cursor app to front so its RemoteAgentHost bridge connects.
pub async fn launch_cursor_app() -> Result<()> {
    #[cfg(target_os = "macos")]
    {
        Command::new("open")
            .arg("-a")
            .arg("Cursor")
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .map_err(|error| Error::Config(format!("failed to launch Cursor: {error}")))?;
        Ok(())
    }

    #[cfg(not(target_os = "macos"))]
    {
        Command::new("cursor")
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .map_err(|error| Error::Config(format!("failed to launch Cursor: {error}")))?;
        Ok(())
    }
}

/// Opens a jailed workspace (or specific file inside it) in the local desktop Cursor IDE window.
pub async fn open_in_cursor_ide(
    allowed_workspaces: Vec<String>,
    workspace: String,
    relative_path: Option<String>,
) -> Result<()> {
    let rel = relative_path
        .as_deref()
        .map(str::trim)
        .unwrap_or_default()
        .to_owned();
    let (root, target) = tokio::task::spawn_blocking(move || {
        resolve_jailed_path(&allowed_workspaces, &workspace, &rel)
    })
    .await
    .map_err(|error| Error::Store(format!("open_in_cursor_ide task failed: {error}")))??;

    #[cfg(target_os = "macos")]
    {
        let cli = Path::new("/Applications/Cursor.app/Contents/Resources/app/bin/cursor");
        if cli.exists() {
            let mut cmd = Command::new(cli);
            cmd.arg(&root);
            if target != root {
                cmd.arg("-g").arg(&target);
            }
            let _ = cmd
                .stdin(Stdio::null())
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .spawn();
            return Ok(());
        }
        let mut cmd = Command::new("open");
        cmd.arg("-a").arg("Cursor").arg(&target);
        cmd.stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .map_err(|error| Error::Config(format!("failed to launch Cursor IDE: {error}")))?;
        Ok(())
    }

    #[cfg(not(target_os = "macos"))]
    {
        let mut cmd = Command::new("cursor");
        cmd.arg(&root);
        if target != root {
            cmd.arg("-g").arg(&target);
        }
        cmd.stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .map_err(|error| Error::Config(format!("failed to launch Cursor IDE: {error}")))?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn path_reference_is_scoped_to_the_requested_root() {
        let dir = tempfile::tempdir().unwrap();
        let roots = ["left", "right"].map(|name| dir.path().join(name).display().to_string());
        for root in &roots {
            std::fs::create_dir(root).unwrap();
            std::fs::write(format!("{root}/same.txt"), "private body").unwrap();
        }
        let pick = |index: usize| PathReference {
            workspace: roots[index].clone(),
            path: "same.txt".into(),
        };
        let text = insert_paths("read", &roots, vec![pick(1)]).unwrap();
        assert!(text.contains("right") && !text.contains("left") && !text.contains("private body"));
        assert!(insert_paths("read", &roots[..1], vec![pick(1)]).is_err());
    }

    #[tokio::test]
    async fn jail_blocks_traversal_and_unlisted_workspaces() {
        let dir = tempfile::tempdir().unwrap();
        let ws = dir.path().join("project");
        let outside = dir.path().join("secret.txt");
        std::fs::create_dir_all(&ws).unwrap();
        std::fs::write(ws.join("hello.rs"), "fn main() {}\n").unwrap();
        std::fs::write(&outside, "top-secret").unwrap();

        let ws_str = ws.to_string_lossy().into_owned();
        let allowed = vec![ws_str.clone()];

        // Valid file succeeds.
        let file = read_text_file(allowed.clone(), ws_str.clone(), "hello.rs".into())
            .await
            .unwrap();
        assert!(file.content.contains("fn main"));

        // Traversal rejected.
        assert!(
            read_text_file(allowed.clone(), ws_str.clone(), "../secret.txt".into())
                .await
                .is_err()
        );
        // Unlisted workspace rejected.
        assert!(read_text_file(
            allowed,
            dir.path().to_string_lossy().into_owned(),
            "secret.txt".into()
        )
        .await
        .is_err());
    }

    #[tokio::test]
    async fn search_files_matches_ranked_and_skips_ignored_dirs() {
        let dir = tempfile::tempdir().unwrap();
        let ws = dir.path().join("repo");
        std::fs::create_dir_all(ws.join("src/components")).unwrap();
        std::fs::create_dir_all(ws.join("node_modules/pkg")).unwrap();
        std::fs::write(ws.join("index.html"), "<h1>hi</h1>").unwrap();
        std::fs::write(ws.join("src/components/IndexCard.tsx"), "export {}").unwrap();
        std::fs::write(ws.join("node_modules/pkg/index.js"), "").unwrap();

        let ws_str = ws.to_string_lossy().into_owned();
        let hits = search_files(vec![ws_str.clone()], ws_str, "index".into())
            .await
            .unwrap();
        let paths: Vec<&str> = hits.iter().map(|e| e.path.as_str()).collect();
        assert_eq!(paths, vec!["index.html", "src/components/IndexCard.tsx"]);
    }
}
