//! Bundled official plugins available for on-demand installation from the marketplace.
use std::{collections::HashMap, path::Path};

use base64::{engine::general_purpose::STANDARD, Engine};

use super::{
    definition::write_if_changed,
    manifest::{
        version_greater, PluginKind, PluginManifest, PluginSourceKind, PluginSourceMeta,
        SOURCE_META_FILE_NAME,
    },
    marketplace::{InstallRemotePluginResult, RemotePluginInstallStatus, RemotePluginItem},
};
use crate::{Error, Result};

/// 随二进制打包的内置插件文件;发布构建没有源码目录,靠这里预装。
const CODEX_AUTH: &[(&str, &str)] = &[
    (
        "plugin.json",
        include_str!(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/plugins/build-in/codex-auth/plugin.json"
        )),
    ),
    (
        "main.ts",
        include_str!(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/plugins/build-in/codex-auth/main.ts"
        )),
    ),
    (
        "provider.ts",
        include_str!(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/plugins/build-in/codex-auth/provider.ts"
        )),
    ),
    (
        "models.ts",
        include_str!(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/plugins/build-in/codex-auth/models.ts"
        )),
    ),
    (
        "oauth.ts",
        include_str!(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/plugins/build-in/codex-auth/oauth.ts"
        )),
    ),
    (
        "resources.ts",
        include_str!(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/plugins/build-in/codex-auth/resources.ts"
        )),
    ),
    (
        "assets/codex.svg",
        include_str!(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/plugins/build-in/codex-auth/assets/codex.svg"
        )),
    ),
];

const GROK_AUTH: &[(&str, &str)] = &[
    (
        "plugin.json",
        include_str!(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/plugins/build-in/grok-auth/plugin.json"
        )),
    ),
    (
        "main.ts",
        include_str!(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/plugins/build-in/grok-auth/main.ts"
        )),
    ),
    (
        "provider.ts",
        include_str!(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/plugins/build-in/grok-auth/provider.ts"
        )),
    ),
    (
        "models.ts",
        include_str!(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/plugins/build-in/grok-auth/models.ts"
        )),
    ),
    (
        "oauth.ts",
        include_str!(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/plugins/build-in/grok-auth/oauth.ts"
        )),
    ),
    (
        "resources.ts",
        include_str!(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/plugins/build-in/grok-auth/resources.ts"
        )),
    ),
    (
        "assets/grok.svg",
        include_str!(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/plugins/build-in/grok-auth/assets/grok.svg"
        )),
    ),
];

const ANTIGRAVITY_AUTH: &[(&str, &str)] = &[
    (
        "plugin.json",
        include_str!(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/plugins/build-in/antigravity-auth/plugin.json"
        )),
    ),
    (
        "main.ts",
        include_str!(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/plugins/build-in/antigravity-auth/main.ts"
        )),
    ),
    (
        "provider.ts",
        include_str!(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/plugins/build-in/antigravity-auth/provider.ts"
        )),
    ),
    (
        "models.ts",
        include_str!(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/plugins/build-in/antigravity-auth/models.ts"
        )),
    ),
    (
        "oauth.ts",
        include_str!(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/plugins/build-in/antigravity-auth/oauth.ts"
        )),
    ),
    (
        "google_oauth.ts",
        include_str!(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/plugins/build-in/antigravity-auth/google_oauth.ts"
        )),
    ),
    (
        "resources.ts",
        include_str!(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/plugins/build-in/antigravity-auth/resources.ts"
        )),
    ),
    (
        "assets/antigravity.svg",
        include_str!(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/plugins/build-in/antigravity-auth/assets/antigravity.svg"
        )),
    ),
];

struct BuiltinBundle {
    dir_name: &'static str,
    providers: &'static [&'static str],
    summary_zh: &'static str,
    summary_en: &'static str,
    files: &'static [(&'static str, &'static str)],
}

const BUILTIN_REGISTRY_URL: &str = "builtin://cr-byok";

const PLUGINS: &[BuiltinBundle] = &[
    BuiltinBundle {
        dir_name: "codex-auth",
        providers: &["codex"],
        summary_zh: "随包附带的 Codex OAuth 原生插件：通过 ChatGPT / OpenAI 订阅登录并同步可用模型。",
        summary_en: "Bundled Codex OAuth native plugin: sign in with ChatGPT / OpenAI subscription and sync available models.",
        files: CODEX_AUTH,
    },
    BuiltinBundle {
        dir_name: "grok-auth",
        providers: &["grok"],
        summary_zh: "随包附带的 Grok OAuth 原生插件：通过 xAI 账号登录并同步 Grok 模型目录。",
        summary_en: "Bundled Grok OAuth native plugin: sign in with your xAI account and sync the Grok model catalog.",
        files: GROK_AUTH,
    },
    BuiltinBundle {
        dir_name: "antigravity-auth",
        providers: &["antigravity"],
        summary_zh: "随包附带的 Google (Antigravity) OAuth 原生插件：通过 Google 账号登录并管理额度。",
        summary_en: "Bundled Google (Antigravity) OAuth native plugin: sign in with your Google account and track quota.",
        files: ANTIGRAVITY_AUTH,
    },
];

/// Returns bundled official plugins as marketplace items (separate "builtin" category).
pub(super) fn catalog_items(installed_versions: &HashMap<String, String>) -> Vec<RemotePluginItem> {
    PLUGINS
        .iter()
        .filter_map(|bundle| {
            let manifest = embedded_manifest(bundle.files).ok()?;
            let installed_version = installed_versions.get(&manifest.id).cloned();
            let status = match installed_version.as_deref() {
                None => RemotePluginInstallStatus::NotInstalled,
                Some(current) if version_greater(&manifest.version, current) => {
                    RemotePluginInstallStatus::UpdateAvailable
                }
                Some(_) => RemotePluginInstallStatus::UpToDate,
            };
            let icon_url = embedded_icon_data_url(bundle.files, &manifest.icon);
            Some(RemotePluginItem {
                id: manifest.id,
                name: manifest.name,
                source: PluginSourceKind::Builtin,
                kind: PluginKind::Native,
                version: Some(manifest.version),
                installed_version,
                status,
                summary_zh: Some(bundle.summary_zh.to_owned()),
                summary_en: Some(bundle.summary_en.to_owned()),
                author: manifest.author,
                icon_url,
                providers: bundle.providers.iter().map(|s| (*s).to_owned()).collect(),
                package_name: None,
                download_url: None,
                sha256: None,
                min_app_version: manifest.min_app_version,
                registry_url: BUILTIN_REGISTRY_URL.to_owned(),
            })
        })
        .collect()
}

/// Installs or updates a single bundled official plugin into the managed `installed` directory.
pub(super) fn install_one(installed: &Path, plugin_id: &str) -> Result<InstallRemotePluginResult> {
    let bundle = PLUGINS
        .iter()
        .find(|bundle| {
            embedded_manifest(bundle.files)
                .map(|manifest| manifest.id == plugin_id)
                .unwrap_or(false)
        })
        .ok_or_else(|| Error::RunNotFound(format!("built-in plugin '{plugin_id}'")))?;
    let manifest = embedded_manifest(bundle.files)?;
    let directory = installed.join(bundle.dir_name);
    write_plugin(&directory, bundle.files)?;
    let meta = PluginSourceMeta {
        source: PluginSourceKind::Builtin,
        kind: PluginKind::Native,
        package_name: None,
        display_name: Some(manifest.name.clone()),
        registry_url: Some(BUILTIN_REGISTRY_URL.to_owned()),
        icon_url: None,
    };
    meta.write(&directory)?;
    Ok(InstallRemotePluginResult {
        plugin_id: manifest.id,
        name: manifest.name,
        version: manifest.version,
        kind: PluginKind::Native,
        source: PluginSourceKind::Builtin,
    })
}

pub(super) fn is_builtin_id(plugin_id: &str) -> bool {
    PLUGINS.iter().any(|bundle| {
        embedded_manifest(bundle.files)
            .map(|manifest| manifest.id == plugin_id)
            .unwrap_or(false)
    })
}

fn embedded_manifest(files: &[(&str, &str)]) -> Result<PluginManifest> {
    let manifest = files
        .iter()
        .find(|(name, _)| *name == "plugin.json")
        .map(|(_, content)| *content)
        .expect("built-in plugin bundles plugin.json");
    Ok(serde_json::from_str(manifest)?)
}

fn embedded_icon_data_url(files: &[(&str, &str)], icon_path: &str) -> Option<String> {
    let content = files
        .iter()
        .find(|(name, _)| *name == icon_path)
        .map(|(_, content)| *content)?;
    if icon_path.ends_with(".svg") {
        Some(format!(
            "data:image/svg+xml;base64,{}",
            STANDARD.encode(content.as_bytes())
        ))
    } else {
        None
    }
}

fn write_plugin(directory: &Path, files: &[(&str, &str)]) -> Result<()> {
    for (relative, content) in files {
        let path = directory.join(relative);
        let parent = path.parent().expect("plugin file path has a parent");
        std::fs::create_dir_all(parent)?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(parent, std::fs::Permissions::from_mode(0o700))?;
        }
        write_if_changed(&path, content)?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o600))?;
        }
    }
    prune_unknown_files(directory, directory, files)?;
    Ok(())
}

/// 删除插件目录中不在嵌入清单里的文件与空目录(旧版本残留)。
fn prune_unknown_files(root: &Path, directory: &Path, files: &[(&str, &str)]) -> Result<()> {
    for entry in std::fs::read_dir(directory)? {
        let entry = entry?;
        let path = entry.path();
        if entry.file_type()?.is_dir() {
            prune_unknown_files(root, &path, files)?;
            if std::fs::read_dir(&path)?.next().is_none() {
                std::fs::remove_dir(&path)?;
            }
            continue;
        }
        let known = files
            .iter()
            .any(|(relative, _)| root.join(relative) == path)
            || root.join(SOURCE_META_FILE_NAME) == path;
        if !known {
            std::fs::remove_file(&path)?;
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn embedded_main() -> &'static str {
        CODEX_AUTH
            .iter()
            .find(|(name, _)| *name == "main.ts")
            .unwrap()
            .1
    }

    #[test]
    fn install_one_writes_bundled_plugin_and_catalog_reflects_status() {
        let root = tempfile::tempdir().unwrap();
        let before = catalog_items(&HashMap::new());
        assert_eq!(before.len(), 3);
        assert!(before
            .iter()
            .all(|item| item.source == PluginSourceKind::Builtin
                && item.status == RemotePluginInstallStatus::NotInstalled));

        let installed = install_one(root.path(), "dev.crbyok.examples.codex-auth").unwrap();
        assert_eq!(installed.plugin_id, "dev.crbyok.examples.codex-auth");
        assert_eq!(installed.source, PluginSourceKind::Builtin);

        let plugin = root.path().join("codex-auth");
        assert_eq!(
            std::fs::read_to_string(plugin.join("main.ts")).unwrap(),
            embedded_main()
        );
        assert!(plugin.join(SOURCE_META_FILE_NAME).is_file());

        let mut versions = HashMap::new();
        versions.insert(installed.plugin_id.clone(), installed.version.clone());
        let after = catalog_items(&versions);
        let codex = after
            .iter()
            .find(|item| item.id == "dev.crbyok.examples.codex-auth")
            .unwrap();
        assert_eq!(codex.status, RemotePluginInstallStatus::UpToDate);
    }
}
