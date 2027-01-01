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

pub(super) const CODEX_PLAN_ID: &str = "dev.crbyok.codex-plan";

pub(super) const CODEX_RELEASES: &str = include_str!("../../plugins/build-in/codex-plan/cli.json");
pub(super) const CODEX_PLAN: &[(&str, &str)] = &[
    (
        "plugin.json",
        include_str!("../../plugins/build-in/codex-plan/plugin.json"),
    ),
    (
        "main.ts",
        include_str!("../../plugins/build-in/codex-plan/main.ts"),
    ),
    (
        "oauth.ts",
        include_str!("../../plugins/build-in/codex-plan/oauth.ts"),
    ),
    ("cli.json", CODEX_RELEASES),
    (
        "assets/codex.svg",
        include_str!("../../plugins/build-in/codex-plan/assets/codex.svg"),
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

pub(super) const ANTIGRAVITY_ACP_ID: &str = "dev.crbyok.antigravity-acp";
pub(super) const AGY_RELEASES: &str =
    include_str!("../../plugins/build-in/antigravity-acp/cli.json");

const ANTIGRAVITY_ACP: &[(&str, &str)] = &[
    (
        "plugin.json",
        include_str!("../../plugins/build-in/antigravity-acp/plugin.json"),
    ),
    ("cli.json", AGY_RELEASES),
    (
        "assets/antigravity.svg",
        include_str!("../../plugins/build-in/antigravity-acp/assets/antigravity.svg"),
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
        dir_name: "codex-plan",
        providers: &[],
        summary_zh: "使用 ChatGPT 登录，由官方 Codex App Server 独立处理对话和委派任务。",
        summary_en: "Sign in with ChatGPT to run conversations and delegated tasks through the official Codex App Server.",
        files: CODEX_PLAN,
    },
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
        dir_name: "antigravity-acp",
        providers: &[],
        summary_zh: "通过 Google 登录官方 Antigravity CLI。支持桌面会话，也可启用 Cursor 子 Agent 委派独立任务，不分发模型。",
        summary_en: "Use Google sign-in with the official Antigravity CLI for desktop chat and optional Cursor subagent tasks. No model routing.",
        files: ANTIGRAVITY_ACP,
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
                // trusted_codex requires the exact bundled manifest, even after a version reset.
                Some(current) if manifest.id == CODEX_PLAN_ID && current != manifest.version => {
                    RemotePluginInstallStatus::UpdateAvailable
                }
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
    fn codex_can_be_realigned_to_the_bundled_version() {
        let catalog = catalog_items(&HashMap::from([
            (CODEX_PLAN_ID.to_owned(), "0.2.0".to_owned()),
            (ANTIGRAVITY_ACP_ID.to_owned(), "0.1.0".to_owned()),
        ]));
        let item = |id: &str| catalog.iter().find(|item| item.id == id).unwrap();
        let codex = item(CODEX_PLAN_ID);
        let antigravity = item(ANTIGRAVITY_ACP_ID);
        assert_eq!(codex.version.as_deref(), Some("0.1.0"));
        assert_eq!(antigravity.version, codex.version);
        assert_eq!(codex.status, RemotePluginInstallStatus::UpdateAvailable);
        assert_eq!(antigravity.status, RemotePluginInstallStatus::UpToDate);
    }

    #[test]
    fn install_one_writes_bundled_plugin_and_catalog_reflects_status() {
        let root = tempfile::tempdir().unwrap();
        let before = catalog_items(&HashMap::new());
        assert_eq!(before.len(), 5);
        let plan = install_one(root.path(), CODEX_PLAN_ID).unwrap();
        let dir = root.path().join("codex-plan");
        assert_eq!(plan.plugin_id, CODEX_PLAN_ID);
        let manifest = embedded_manifest(CODEX_PLAN).unwrap();
        manifest.validate(&dir).unwrap();
        assert_eq!(manifest.permissions.network, ["auth.openai.com"]);
        for (path, contents) in CODEX_PLAN {
            assert_eq!(std::fs::read_to_string(dir.join(path)).unwrap(), *contents);
        }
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
