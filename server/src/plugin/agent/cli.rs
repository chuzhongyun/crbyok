//! Official releases pinned from Google's updater and OpenAI's native npm packages.
//! Only the compiled-in manifest is trusted. The UI cannot supply a URL or binary.
use serde::Deserialize;
use sha2::{Digest, Sha512};
use std::{
    io::{self, Read, Seek, Write},
    path::{Path, PathBuf},
    time::Duration,
};
use tempfile::NamedTempFile;

#[derive(Deserialize)]
struct Release {
    version: String,
    url: String,
    sha512: String,
}

fn release(kind: super::Kind) -> Result<Release, &'static str> {
    let os = match std::env::consts::OS {
        "macos" => "darwin",
        os => os,
    };
    let arch = match std::env::consts::ARCH {
        "x86_64" => "amd64",
        "aarch64" => "arm64",
        _ => return Err("unsupported"),
    };
    serde_json::from_str::<std::collections::HashMap<String, Release>>(match kind {
        super::Kind::Antigravity => super::super::builtin::AGY_RELEASES,
        super::Kind::Codex => super::super::builtin::CODEX_RELEASES,
    })
    .map_err(|_| "manifest")?
    .remove(&format!("{os}_{arch}"))
    .ok_or("unsupported")
}

pub(super) async fn ensure(
    kind: super::Kind,
    root: &Path,
    downloading: impl FnOnce() -> Result<(), &'static str>,
) -> Result<PathBuf, &'static str> {
    let release = release(kind)?;
    let dir = root.join("bin").join(&release.version);
    let target = dir.join(format!(
        "{}{}",
        kind.command(),
        std::env::consts::EXE_SUFFIX
    ));
    if target.is_file() {
        return Ok(target);
    }
    downloading()?;
    tokio::fs::create_dir_all(&dir)
        .await
        .map_err(|_| "storage")?;
    let mut response = reqwest::Client::builder()
        .redirect(reqwest::redirect::Policy::none())
        .timeout(Duration::from_secs(600))
        .build()
        .map_err(|_| "download")?
        .get(&release.url)
        .send()
        .await
        .and_then(reqwest::Response::error_for_status)
        .map_err(|_| "download")?;
    let mut archive = tempfile::tempfile_in(&dir).map_err(|_| "storage")?;
    let mut hash = Sha512::new();
    let mut bytes = 0;
    while let Some(chunk) = response.chunk().await.map_err(|_| "download")? {
        bytes += chunk.len();
        if bytes > 512 * 1024 * 1024 {
            return Err("download");
        }
        hash.update(&chunk);
        archive.write_all(&chunk).map_err(|_| "storage")?;
    }
    if hex::encode(hash.finalize()) != release.sha512 {
        return Err("checksum");
    }
    tokio::task::spawn_blocking(move || {
        archive.rewind()?;
        install(archive, &target, kind, release.url.ends_with(".exe"))?;
        Ok::<_, io::Error>(target)
    })
    .await
    .map_err(|_| "storage")?
    .map_err(|_| "storage")
}

fn install(mut input: impl Read, target: &Path, kind: super::Kind, exe: bool) -> io::Result<()> {
    let mut file = NamedTempFile::new_in(target.parent().unwrap())?;
    if exe {
        io::copy(&mut input, &mut file)?;
    } else {
        let mut archive = tar::Archive::new(flate2::read::GzDecoder::new(input));
        let mut found = false;
        for entry in archive.entries()? {
            let mut entry = entry?;
            let path = entry.path()?;
            let matches = match kind {
                super::Kind::Antigravity => path.file_name() == Some("antigravity".as_ref()),
                super::Kind::Codex => {
                    path.starts_with("package/vendor")
                        && path.ends_with(Path::new("bin").join(target.file_name().unwrap()))
                }
            };
            if matches && entry.header().entry_type().is_file() {
                io::copy(&mut entry, &mut file)?;
                found = true;
                break;
            }
        }
        if !found {
            return Err(io::ErrorKind::InvalidData.into());
        }
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        file.as_file()
            .set_permissions(std::fs::Permissions::from_mode(0o700))?;
    }
    file.persist(target)?;
    Ok(())
}
