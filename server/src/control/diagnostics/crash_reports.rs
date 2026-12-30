//! Project recognized OS records into a closed schema. Never copy report text.
use serde_json::{json, Value};
use std::{
    fs,
    io::Read,
    path::{Path, PathBuf},
    time::{Duration, Instant, SystemTime},
};

#[derive(Default)]
pub(super) struct Reports {
    pub items: Vec<Vec<u8>>,
    pub omitted: usize,
    pub warnings: Vec<String>,
}
#[cfg(any(target_os = "macos", test))]
fn mac(data: &[u8]) -> Option<(&'static str, Option<String>)> {
    let mut objects = serde_json::Deserializer::from_slice(data).into_iter::<Value>();
    let header = objects.next()?.ok()?;
    let body = objects.next()?.ok()?;
    if objects.next().is_some()
        || header["bundleID"] != "dev.crbyok.desktop"
        || body["procName"] != "crbyok-desktop"
    {
        return None;
    }
    if header["bug_type"] != "309" {
        return None;
    }
    let signal = body["exception"]["signal"]
        .as_str()
        .filter(|s| {
            matches!(
                *s,
                "SIGABRT" | "SIGBUS" | "SIGSEGV" | "SIGILL" | "SIGTRAP" | "SIGFPE" | "SIGKILL"
            )
        })
        .map(str::to_owned);
    Some(("crash", signal))
}

#[cfg(any(target_os = "macos", test))]
fn mac_hang(data: &[u8]) -> Option<(&'static str, Option<String>)> {
    let text = std::str::from_utf8(data).ok()?;
    let field = |key| {
        text.lines()
            .take(64)
            .filter_map(|l| l.split_once(':'))
            .find(|(k, _)| *k == key)
            .map(|(_, v)| v.trim())
    };
    if field("Identifier")? != "dev.crbyok.desktop"
        || field("Command")? != "crbyok-desktop"
        || !matches!(field("Event")?, "hang" | "unresponsive")
    {
        return None;
    }
    Some(("hang", None))
}

#[cfg(any(windows, test))]
fn wer(data: &[u8]) -> Option<(&'static str, Option<String>)> {
    let text = if let Some(bytes) = data.strip_prefix(&[255, 254]) {
        let (pairs, rest) = bytes.as_chunks::<2>();
        if !rest.is_empty() {
            return None;
        }
        String::from_utf16(
            &pairs
                .iter()
                .map(|p| u16::from_le_bytes(*p))
                .collect::<Vec<_>>(),
        )
        .ok()?
    } else {
        std::str::from_utf8(data)
            .ok()?
            .trim_start_matches('\u{feff}')
            .to_owned()
    };
    let field = |key| {
        text.lines()
            .filter_map(|l| l.split_once('='))
            .find(|(k, _)| *k == key)
            .map(|(_, v)| v.trim())
    };
    if !field("AppPath")?
        .rsplit('\\')
        .next()?
        .eq_ignore_ascii_case("crbyok-desktop.exe")
        || !field("Sig[0].Value")?.eq_ignore_ascii_case("crbyok-desktop.exe")
    {
        return None;
    }
    match field("EventType")? {
        "APPCRASH" => Some((
            "crash",
            field("Sig[6].Value")
                .filter(|s| s.len() == 8 && s.bytes().all(|b| b.is_ascii_hexdigit()))
                .map(str::to_owned),
        )),
        "AppHangB1" | "AppHangXProcB1" => Some(("hang", None)),
        _ => None,
    }
}

fn roots() -> Vec<PathBuf> {
    #[cfg(target_os = "macos")]
    return dirs::home_dir()
        .into_iter()
        .map(|d| d.join("Library/Logs/DiagnosticReports"))
        .chain([PathBuf::from("/Library/Logs/DiagnosticReports")])
        .flat_map(|p| [p.join("Retired"), p])
        .collect();
    #[cfg(windows)]
    return ["LOCALAPPDATA", "ProgramData"]
        .iter()
        .filter_map(std::env::var_os)
        .flat_map(|p| {
            ["ReportArchive", "ReportQueue"]
                .map(|d| PathBuf::from(&p).join(r"Microsoft\Windows\WER").join(d))
        })
        .collect();
    #[cfg(not(any(windows, target_os = "macos")))]
    Vec::new()
}

fn candidate(path: PathBuf) -> Option<PathBuf> {
    let name = path.file_name()?.to_str()?.to_ascii_lowercase();
    if cfg!(windows) {
        if !(name.starts_with("appcrash_crbyok-desktop.exe_")
            || name.starts_with("apphang_crbyok-desktop.exe_"))
        {
            return None;
        }
        Some(path.join("Report.wer"))
    } else {
        (name.starts_with("crbyok-desktop")
            && matches!(
                path.extension()?.to_str()?,
                "ips" | "hang" | "spin" | "diag"
            ))
        .then_some(path)
    }
}

fn regular(path: &Path) -> bool {
    path.ancestors().filter(|p| p.has_root()).all(|p| {
        fs::symlink_metadata(p).is_ok_and(|m| {
            #[cfg(windows)]
            {
                use std::os::windows::fs::MetadataExt;
                if m.file_attributes() & 0x400 != 0 {
                    return false;
                }
            }
            !m.is_symlink()
        })
    })
}

fn parse(_path: &Path, _data: &[u8]) -> Option<(&'static str, Option<String>)> {
    #[cfg(target_os = "macos")]
    return if _path.extension()? == "ips" {
        mac(_data)
    } else {
        mac_hang(_data)
    };
    #[cfg(windows)]
    return wer(_data);
    #[cfg(not(any(target_os = "macos", windows)))]
    None
}

pub(super) fn collect() -> Reports {
    let mut result = Reports::default();
    let mut candidates = Vec::new();
    let start = Instant::now();
    let mut denied = false;
    for dir in roots() {
        if !dir.try_exists().unwrap_or_else(|_| {
            denied = true;
            false
        }) || !regular(&dir)
        {
            continue;
        }
        let Ok(entries) = fs::read_dir(dir) else {
            denied = true;
            continue;
        };
        for entry in entries.take(1024).flatten() {
            if start.elapsed() > Duration::from_secs(3) {
                break;
            }
            let Some(path) = candidate(entry.path()) else {
                continue;
            };
            if !regular(&path) {
                continue;
            }
            let Ok(meta) = fs::symlink_metadata(&path) else {
                denied = true;
                continue;
            };
            let Ok(time) = meta.modified() else { continue };
            if meta.is_file() && time.elapsed().is_ok_and(|d| d.as_secs() <= 604800) {
                candidates.push((time, path, meta.len()));
            }
        }
    }
    candidates.sort_by_key(|(t, _, _)| std::cmp::Reverse(*t));
    result.omitted = candidates.len();
    let mut budget = 16 * 1024 * 1024;
    for (time, path, size) in candidates {
        if result.items.len() >= 8 || start.elapsed() > Duration::from_secs(3) {
            break;
        }
        if size > 4 * 1024 * 1024 || size > budget {
            continue;
        }
        let mut options = fs::OpenOptions::new();
        options.read(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            options.custom_flags(libc::O_NOFOLLOW);
        }
        let Ok(f) = options.open(&path) else {
            denied = true;
            continue;
        };
        let mut bytes = vec![];
        budget -= size;
        if f.take(size).read_to_end(&mut bytes).is_err() || bytes.len() as u64 != size {
            continue;
        }
        let Some((kind, code)) = parse(&path, &bytes) else {
            continue;
        };
        let minute = time
            .duration_since(SystemTime::UNIX_EPOCH)
            .unwrap_or_default()
            .as_secs()
            / 60;
        let item = json!({"kind":kind,"code":code,"modified_minute":minute})
            .to_string()
            .into_bytes();
        if !result.items.contains(&item) {
            result.items.push(item);
            result.omitted -= 1;
        }
    }
    if denied {
        result.warnings.push("permission".into())
    }
    if start.elapsed() > Duration::from_secs(3) {
        result.warnings.push("timeout".into())
    }
    result
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn only_project_verified_faults() {
        let ips=br#"{"bundleID":"dev.crbyok.desktop","bug_type":"309"}
{"procName":"crbyok-desktop","path":"private","exception":{"signal":"SIGABRT","message":"private"}}"#;
        assert_eq!(mac(ips), Some(("crash", Some("SIGABRT".into()))));
        assert_eq!(mac(b"{} {}"), None);
        assert_eq!(
            mac_hang(b"Command: crbyok-desktop\nIdentifier: dev.crbyok.desktop\nEvent: hang"),
            Some(("hang", None))
        );
        let report="EventType=APPCRASH\r\nAppPath=C:\\private\\crbyok-desktop.exe\r\nSig[0].Value=crbyok-desktop.exe\r\nSig[6].Value=c0000005";
        let wide = std::iter::once(0xfeff)
            .chain(report.encode_utf16())
            .flat_map(u16::to_le_bytes)
            .collect::<Vec<_>>();
        assert_eq!(wer(&wide), Some(("crash", Some("c0000005".into()))));
        assert_eq!(wer(report.as_bytes()), wer(&wide));
        assert_eq!(wer(&[255, 254, 0]), None);
    }
}
