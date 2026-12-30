//! Shared scoped proxy environment builder and restart-recovery marker for
//! launching Cursor / Grok Build (and its local Molten `agent-host-daemon`)
//! through CR BYOK without mutating global shell profiles, system proxy, or
//! application bundles.

use std::{ffi::OsString, path::Path};

use crate::{Error, Result};

pub(in crate::local_app) type Environment = Vec<(&'static str, OsString)>;

fn conflict(key: &str) -> Error {
    Error::Config(format!(
        "已有 {key} 与本次代理启动冲突，原值已保留。请检查环境设置或选择普通启动。"
    ))
}

fn excludes_cursor(entry: &str) -> bool {
    let entry = entry.to_ascii_lowercase();
    let authority = entry
        .split_once("://")
        .map_or(entry.as_str(), |(_, rest)| rest);
    let host = authority
        .split([':', '/', '?', '#'])
        .next()
        .unwrap_or_default()
        .trim_end_matches('.');
    let suffix = host.trim_start_matches(['*', '.']);
    host == "*" || matches!(suffix, "sh" | "cursor.sh") || suffix.ends_with(".cursor.sh")
}

pub(in crate::local_app) fn proxy_environment(
    url: &str,
    ca: &Path,
    inherited: impl IntoIterator<Item = (OsString, OsString)>,
) -> Result<Environment> {
    let mut env: Environment = vec![
        ("HTTP_PROXY", url.into()),
        ("HTTPS_PROXY", url.into()),
        ("http_proxy", url.into()),
        ("https_proxy", url.into()),
        ("NODE_USE_ENV_PROXY", "1".into()),
        ("NODE_EXTRA_CA_CERTS", ca.into()),
    ];
    let mut bypass = Vec::<String>::new();
    for (name, value) in inherited {
        if value.is_empty() {
            continue;
        }
        let Some(key) = name.to_str() else { continue };
        if key.eq_ignore_ascii_case("NO_PROXY") {
            let entries = value.to_str().ok_or_else(|| conflict("NO_PROXY"))?;
            for entry in entries
                .split(|c: char| c == ',' || c.is_ascii_whitespace())
                .map(str::trim)
                .filter(|s| !s.is_empty())
            {
                if entry.contains(';') || excludes_cursor(entry) {
                    return Err(conflict("NO_PROXY"));
                }
                if !bypass.iter().any(|s| s.eq_ignore_ascii_case(entry)) {
                    bypass.push(entry.into());
                }
            }
        } else if key.eq_ignore_ascii_case("ALL_PROXY") {
            if value != url {
                return Err(conflict("ALL_PROXY"));
            }
        } else if let Some((name, expected)) =
            env.iter().find(|(name, _)| key.eq_ignore_ascii_case(name))
        {
            if &value != expected {
                return Err(conflict(name));
            }
        }
    }
    for host in ["127.0.0.1", "localhost", "::1"] {
        if !bypass.iter().any(|s| s.eq_ignore_ascii_case(host)) {
            bypass.push(host.into());
        }
    }
    let no_proxy: OsString = bypass.join(",").into();
    env.push(("NO_PROXY", no_proxy.clone()));
    env.push(("no_proxy", no_proxy));
    Ok(env)
}

pub(in crate::local_app) async fn environment(url: &str, ca: &Path) -> Result<Environment> {
    if !tokio::fs::metadata(ca).await.is_ok_and(|m| m.is_file()) {
        return Err(Error::Config(
            "找不到本地 CA 公开证书，请检查接管设置".into(),
        ));
    }
    proxy_environment(url, ca, std::env::vars_os())
}

// An empty marker survives an abrupt server exit. It stores no launch parameters.
pub(in crate::local_app) async fn mark_proxy_launch(path: &Path) -> Result<()> {
    match tokio::fs::File::create_new(path).await {
        Ok(_) => Ok(()),
        Err(error)
            if error.kind() == std::io::ErrorKind::AlreadyExists
                && tokio::fs::symlink_metadata(path)
                    .await
                    .is_ok_and(|m| m.file_type().is_file()) =>
        {
            Ok(())
        }
        Err(_) => Err(Error::Config(
            "无法保存代理启动恢复标记，请检查数据目录权限。".into(),
        )),
    }
}

pub(in crate::local_app) async fn clear_proxy_launch(path: &Path) {
    if let Err(error) = tokio::fs::remove_file(path).await {
        if error.kind() != std::io::ErrorKind::NotFound {
            tracing::warn!("Could not clear Cursor proxy launch marker");
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn proxy_environment_exports_both_uppercase_and_lowercase_proxy_vars() {
        let ca = Path::new("/tmp/ca.crt");
        let vars = proxy_environment("http://127.0.0.1:8787", ca, []).unwrap();
        let get = |key: &str| {
            vars.iter()
                .find(|(k, _)| *k == key)
                .map(|(_, v)| v.to_string_lossy().into_owned())
        };
        assert_eq!(get("HTTP_PROXY").as_deref(), Some("http://127.0.0.1:8787"));
        assert_eq!(get("http_proxy").as_deref(), Some("http://127.0.0.1:8787"));
        assert_eq!(get("HTTPS_PROXY").as_deref(), Some("http://127.0.0.1:8787"));
        assert_eq!(get("https_proxy").as_deref(), Some("http://127.0.0.1:8787"));
        assert_eq!(get("NO_PROXY").as_deref(), Some("127.0.0.1,localhost,::1"));
        assert_eq!(get("no_proxy").as_deref(), Some("127.0.0.1,localhost,::1"));
    }

    #[test]
    fn proxy_environment_rejects_conflicting_lowercase_host_proxy() {
        let ca = Path::new("/tmp/ca.crt");
        let err = proxy_environment(
            "http://127.0.0.1:8787",
            ca,
            [(
                OsString::from("https_proxy"),
                OsString::from("http://10.0.0.1:7890"),
            )],
        )
        .unwrap_err();
        assert!(err.to_string().contains("HTTPS_PROXY"));
    }
}
