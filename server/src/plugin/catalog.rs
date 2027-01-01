//! Discovers plugin manifests and evaluates serializable TypeScript definitions.
use std::{
    collections::BTreeMap,
    fs,
    path::{Path, PathBuf},
};

use base64::{engine::general_purpose::STANDARD, Engine};

use super::{
    builtin,
    definition::PluginDefinitionLoader,
    descriptor::PluginModuleDefinition,
    manifest::{
        load_opencode_manifest, validate_id, version_greater, PluginKind, PluginManifest,
        PluginSourceKind, PluginSourceMeta,
    },
};
use crate::{config, Error, Result};

const MANIFEST_FILE_NAME: &str = "plugin.json";
const PACKAGE_FILE_NAME: &str = "package.json";
const MAX_ICON_BYTES: u64 = 1024 * 1024;

#[derive(Clone)]
pub struct PluginCatalog {
    roots: Vec<PathBuf>,
    installed_root: PathBuf,
    definition_loader: PluginDefinitionLoader,
    app_version: String,
}

#[derive(Clone)]
pub(crate) struct StaticPluginInfo {
    pub directory: PathBuf,
    pub manifest: PluginManifest,
    pub icon: String,
    pub kind: PluginKind,
    pub source: PluginSourceKind,
    pub can_uninstall: bool,
}

#[derive(Clone)]
pub(crate) struct PluginEntry {
    pub directory: PathBuf,
    pub entry: PathBuf,
    pub manifest: PluginManifest,
    pub definition: PluginModuleDefinition,
    pub icon: String,
    pub kind: PluginKind,
    pub source: PluginSourceKind,
    pub can_uninstall: bool,
    pub load_error: Option<String>,
}

impl PluginCatalog {
    pub fn managed(app_version: String) -> Result<Self> {
        let installed = config::managed_data_dir()?.join("plugins/installed");
        fs::create_dir_all(&installed)?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            fs::set_permissions(&installed, fs::Permissions::from_mode(0o700))?;
        }
        // 内置插件改为在插件市场独立分类中按需安装，且安装后与外部插件一样可随时卸载。
        let roots = vec![installed.clone()];
        Ok(Self {
            roots,
            installed_root: installed,
            definition_loader: PluginDefinitionLoader::managed()?,
            app_version,
        })
    }

    pub(crate) fn loader(&self) -> &PluginDefinitionLoader {
        &self.definition_loader
    }

    pub(super) fn agent_installed(&self, kind: super::agent::Kind) -> bool {
        let dir = self.installed_root.join(kind.directory());
        (kind != super::agent::Kind::Codex || trusted_codex(&dir))
            && dir.join(MANIFEST_FILE_NAME).is_file()
            && load_static_plugin(&dir, &self.app_version, true)
                .is_ok_and(|p| p.manifest.id == kind.id() && p.source == PluginSourceKind::Builtin)
    }

    pub(crate) fn installed_root(&self) -> &Path {
        &self.installed_root
    }

    pub(crate) fn app_version(&self) -> &str {
        &self.app_version
    }

    pub(crate) async fn entries(&self, executable: &Path) -> Vec<PluginEntry> {
        let mut targets = Vec::new();
        for root in &self.roots {
            let is_installed_root = root == &self.installed_root;
            let mut directories = match child_directories(root) {
                Ok(value) => value,
                Err(error) => {
                    tracing::warn!(path = %root.display(), %error, "failed to scan plugin directory");
                    continue;
                }
            };
            directories.sort();
            for directory in directories {
                targets.push((directory, is_installed_root));
            }
        }

        let loaded = futures_util::future::join_all(targets.into_iter().map(
            |(directory, is_installed_root)| async move {
                let result = load_plugin(
                    &directory,
                    &self.definition_loader,
                    executable,
                    &self.app_version,
                    is_installed_root,
                )
                .await;
                (directory, result)
            },
        ))
        .await;

        let mut plugins: BTreeMap<String, PluginEntry> = BTreeMap::new();
        for (directory, result) in loaded {
            match result {
                Ok(entry) => {
                    if let Some(existing) = plugins.get(&entry.manifest.id) {
                        if version_greater(&entry.manifest.version, &existing.manifest.version) {
                            plugins.insert(entry.manifest.id.clone(), entry);
                        } else {
                            tracing::warn!(
                                plugin = %entry.manifest.id,
                                path = %directory.display(),
                                "ignoring duplicate plugin"
                            );
                        }
                    } else {
                        plugins.insert(entry.manifest.id.clone(), entry);
                    }
                }
                Err(error) => {
                    tracing::warn!(path = %directory.display(), %error, "ignoring invalid plugin")
                }
            }
        }
        plugins.into_values().collect()
    }

    pub(crate) fn manifests(&self) -> Vec<StaticPluginInfo> {
        let mut plugins: BTreeMap<String, StaticPluginInfo> = BTreeMap::new();
        for root in &self.roots {
            let is_installed_root = root == &self.installed_root;
            let Ok(mut directories) = child_directories(root) else {
                continue;
            };
            directories.sort();
            for directory in directories {
                if let Ok(info) =
                    load_static_plugin(&directory, &self.app_version, is_installed_root)
                {
                    if let Some(existing) = plugins.get(&info.manifest.id) {
                        if version_greater(&info.manifest.version, &existing.manifest.version) {
                            plugins.insert(info.manifest.id.clone(), info);
                        }
                    } else {
                        plugins.insert(info.manifest.id.clone(), info);
                    }
                }
            }
        }
        plugins.into_values().collect()
    }
}

fn child_directories(root: &Path) -> Result<Vec<PathBuf>> {
    if !root.exists() {
        return Ok(Vec::new());
    }
    let mut directories = Vec::new();
    for entry in fs::read_dir(root)? {
        let entry = entry?;
        if entry.file_type()?.is_dir() && !entry.file_name().to_string_lossy().starts_with('.') {
            directories.push(entry.path());
        }
    }
    Ok(directories)
}

/// 应用过旧时拒绝加载,让插件的 minAppVersion 声明生效。
fn require_app_version(manifest: &PluginManifest, app_version: &str) -> Result<()> {
    let Some(minimum) = &manifest.min_app_version else {
        return Ok(());
    };
    if super::manifest::version_at_least(app_version, minimum) {
        return Ok(());
    }
    Err(Error::Config(format!(
        "plugin '{}' requires app version {minimum} or newer (current {app_version})",
        manifest.id
    )))
}

fn load_static_plugin(
    directory: &Path,
    app_version: &str,
    is_installed_root: bool,
) -> Result<StaticPluginInfo> {
    let source_meta = PluginSourceMeta::read(directory);
    if directory.join(MANIFEST_FILE_NAME).is_file() {
        let manifest: PluginManifest =
            serde_json::from_slice(&fs::read(directory.join(MANIFEST_FILE_NAME))?)?;
        manifest.validate(directory)?;
        require_app_version(&manifest, app_version)?;
        let icon = icon_data_url(directory, &manifest.icon)?;
        let is_builtin = builtin::is_builtin_id(&manifest.id);
        let source = source_meta
            .as_ref()
            .map(|meta| meta.source)
            .unwrap_or_else(|| {
                if is_builtin {
                    PluginSourceKind::Builtin
                } else {
                    PluginSourceKind::Custom
                }
            });
        return Ok(StaticPluginInfo {
            directory: directory.to_path_buf(),
            manifest,
            icon,
            kind: PluginKind::Native,
            source,
            can_uninstall: is_installed_root,
        });
    }
    if directory.join(PACKAGE_FILE_NAME).is_file() {
        let manifest = load_opencode_manifest(directory, source_meta.as_ref())?;
        let icon = opencode_icon(directory, &manifest.name, source_meta.as_ref());
        let source = source_meta
            .as_ref()
            .map(|meta| meta.source)
            .unwrap_or(PluginSourceKind::Community);
        return Ok(StaticPluginInfo {
            directory: directory.to_path_buf(),
            manifest,
            icon,
            kind: PluginKind::Opencode,
            source,
            can_uninstall: is_installed_root,
        });
    }
    Err(Error::Config(format!(
        "directory '{}' has neither {MANIFEST_FILE_NAME} nor {PACKAGE_FILE_NAME}",
        directory.display()
    )))
}

fn trusted_codex(directory: &Path) -> bool {
    builtin::CODEX_PLAN.iter().all(|(file, source)| {
        std::fs::read(directory.join(file)).is_ok_and(|bytes| bytes == source.as_bytes())
    })
}

async fn load_plugin(
    directory: &Path,
    loader: &PluginDefinitionLoader,
    executable: &Path,
    app_version: &str,
    is_installed_root: bool,
) -> Result<PluginEntry> {
    let info = load_static_plugin(directory, app_version, is_installed_root)?;
    let entry = directory.join(&info.manifest.entry).canonicalize()?;
    // The desktop owns ACP stdio. Never load a worker or expose a routable provider.
    let loaded = if info.manifest.id == builtin::CODEX_PLAN_ID && !trusted_codex(directory) {
        Err(Error::Config(
            "Update the built-in Codex App Server plugin".into(),
        ))
    } else if info.manifest.id == builtin::ANTIGRAVITY_ACP_ID {
        Ok(PluginModuleDefinition {
            providers: vec![],
            resources: vec![],
        })
    } else {
        match loader.load(executable, directory, &entry, info.kind).await {
            Ok(definition) => match validate_definition(&info.manifest.id, &definition) {
                Ok(()) => Ok(definition),
                Err(error) => Err(error),
            },
            Err(error) => Err(error),
        }
    };
    match loaded {
        Ok(definition) => Ok(PluginEntry {
            directory: info.directory,
            entry,
            manifest: info.manifest,
            definition,
            icon: info.icon,
            kind: info.kind,
            source: info.source,
            can_uninstall: info.can_uninstall,
            load_error: None,
        }),
        Err(error) => {
            tracing::warn!(plugin = %info.manifest.id, %error, "plugin failed to load; surfacing load error");
            Ok(PluginEntry {
                directory: info.directory,
                entry,
                manifest: info.manifest,
                definition: PluginModuleDefinition {
                    providers: Vec::new(),
                    resources: Vec::new(),
                },
                icon: info.icon,
                kind: info.kind,
                source: info.source,
                can_uninstall: info.can_uninstall,
                load_error: Some(error.to_string()),
            })
        }
    }
}

fn opencode_icon(directory: &Path, name: &str, source_meta: Option<&PluginSourceMeta>) -> String {
    for candidate in ["icon.svg", "icon.png", "icon.webp"] {
        if let Ok(data_url) = icon_data_url(directory, candidate) {
            return data_url;
        }
    }
    if let Some(url) = source_meta
        .and_then(|meta| meta.icon_url.as_deref())
        .filter(|url| url.starts_with("https://"))
    {
        return url.to_owned();
    }
    let initial = name
        .chars()
        .find(|ch| ch.is_alphanumeric())
        .unwrap_or('P')
        .to_ascii_uppercase();
    let svg = format!(
        r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 64 64"><rect width="64" height="64" rx="14" fill="#1f2937"/><text x="32" y="42" text-anchor="middle" font-family="system-ui,sans-serif" font-size="28" font-weight="600" fill="#f9fafb">{initial}</text></svg>"##
    );
    format!("data:image/svg+xml;base64,{}", STANDARD.encode(svg))
}

/// 显示文本必须是非空字符串,或全为非空字符串的 locale 映射。
fn validate_localized_text(value: &serde_json::Value, label: &str) -> Result<()> {
    match value {
        serde_json::Value::String(text) if !text.trim().is_empty() => Ok(()),
        serde_json::Value::Object(map)
            if !map.is_empty()
                && map
                    .values()
                    .all(|entry| entry.as_str().is_some_and(|text| !text.trim().is_empty())) =>
        {
            Ok(())
        }
        _ => Err(Error::Config(format!(
            "{label} must be a non-empty string or a locale map of non-empty strings"
        ))),
    }
}

fn validate_definition(plugin_id: &str, definition: &PluginModuleDefinition) -> Result<()> {
    if plugin_id == builtin::CODEX_PLAN_ID {
        if !definition.providers.is_empty()
            || definition.resources.len() != 1
            || definition.resources[0].resource_type != "chatgpt-plan"
        {
            return Err(Error::Config(
                "Update the built-in Codex App Server plugin".into(),
            ));
        }
    } else if definition.providers.is_empty() {
        return Err(Error::Config(format!(
            "plugin '{plugin_id}' must define at least one provider"
        )));
    }
    let mut provider_ids = std::collections::HashSet::new();
    for provider in &definition.providers {
        validate_id(&provider.id, "plugin provider id")?;
        validate_localized_text(
            &provider.display_name,
            &format!(
                "plugin '{plugin_id}' provider '{}' displayName",
                provider.id
            ),
        )?;
        if provider.provider_type.trim().is_empty() {
            return Err(Error::Config(format!(
                "plugin '{plugin_id}' provider '{}' requires providerType",
                provider.id
            )));
        }
        if !provider_ids.insert(provider.id.clone()) {
            return Err(Error::Config(format!(
                "plugin '{plugin_id}' contains duplicate provider '{}'",
                provider.id
            )));
        }
        if let Some(resource_type) = &provider.resource_type {
            if !definition
                .resources
                .iter()
                .any(|resource| &resource.resource_type == resource_type)
            {
                return Err(Error::Config(format!(
                    "plugin '{plugin_id}' provider '{}' consumes undeclared resource '{resource_type}'",
                    provider.id
                )));
            }
        }
    }
    let mut resource_types = std::collections::HashSet::new();
    for resource in &definition.resources {
        validate_id(&resource.resource_type, "plugin resource type")?;
        validate_localized_text(
            &resource.display_name,
            &format!(
                "plugin '{plugin_id}' resource '{}' displayName",
                resource.resource_type
            ),
        )?;
        if !resource_types.insert(resource.resource_type.clone()) {
            return Err(Error::Config(format!(
                "plugin '{plugin_id}' contains duplicate resource type '{}'",
                resource.resource_type
            )));
        }
        for method in &resource.add {
            validate_id(&method.id, "plugin add method id")?;
            if !matches!(
                method.method_type.as_str(),
                super::descriptor::OAUTH2_ADD_METHOD
                    | super::descriptor::OAUTH2_AUTHORIZATION_CODE_ADD_METHOD
                    | super::descriptor::FORM_ADD_METHOD
            ) {
                return Err(Error::Config(format!(
                    "plugin '{plugin_id}' add method '{}' uses unsupported type '{}'",
                    method.id, method.method_type
                )));
            }
            if method.method_type == super::descriptor::OAUTH2_ADD_METHOD
                && method.callback.is_some()
            {
                return Err(Error::Config(format!(
                    "plugin '{plugin_id}' device OAuth method '{}' cannot declare callback settings",
                    method.id
                )));
            }
            if let Some(callback) = &method.callback {
                if callback.port == Some(0) {
                    return Err(Error::Config(format!(
                        "plugin '{plugin_id}' OAuth callback port must be greater than zero"
                    )));
                }
                if let Some(path) = callback.path.as_deref() {
                    if !path.starts_with('/')
                        || path.len() > 128
                        || path.contains('?')
                        || path.contains('#')
                        || path.contains("//")
                    {
                        return Err(Error::Config(format!(
                            "plugin '{plugin_id}' contains invalid OAuth callback path '{path}'"
                        )));
                    }
                }
            }
        }
    }
    Ok(())
}

fn icon_data_url(directory: &Path, relative: &str) -> Result<String> {
    let root = directory.canonicalize()?;
    let path = directory.join(relative).canonicalize()?;
    if !path.starts_with(&root) {
        return Err(Error::Config(format!(
            "plugin icon escapes its directory: {relative}"
        )));
    }
    if fs::metadata(&path)?.len() > MAX_ICON_BYTES {
        return Err(Error::Config(format!(
            "plugin icon exceeds {MAX_ICON_BYTES} bytes: {relative}"
        )));
    }
    let extension = path
        .extension()
        .and_then(|value| value.to_str())
        .unwrap_or_default()
        .to_ascii_lowercase();
    let mime = match extension.as_str() {
        "svg" => "image/svg+xml",
        "png" => "image/png",
        "webp" => "image/webp",
        _ => {
            return Err(Error::Config(format!(
                "unsupported plugin icon: {relative}"
            )))
        }
    };
    Ok(format!(
        "data:{mime};base64,{}",
        STANDARD.encode(fs::read(path)?)
    ))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn repository_examples_have_valid_static_manifests() {
        let root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("plugins/build-in");
        let sdk = tempfile::tempdir().unwrap();
        let catalog = PluginCatalog {
            roots: vec![root.clone()],
            installed_root: root,
            definition_loader: PluginDefinitionLoader::for_test(sdk.path()).unwrap(),
            app_version: env!("CARGO_PKG_VERSION").into(),
        };
        assert!(!catalog.manifests().is_empty());
    }

    #[tokio::test]
    async fn antigravity_is_bundled_without_a_worker_or_routable_models() {
        let root = tempfile::tempdir().unwrap();
        builtin::install_one(root.path(), builtin::ANTIGRAVITY_ACP_ID).unwrap();
        let loader = PluginDefinitionLoader::for_test(root.path()).unwrap();
        let entry = load_plugin(
            &root.path().join("antigravity-acp"),
            &loader,
            Path::new("no-deno"),
            "2.0.9-beta.4",
            true,
        )
        .await
        .unwrap();
        assert_eq!(entry.source, PluginSourceKind::Builtin);
        assert!(entry.load_error.is_none());
        assert!(entry.definition.providers.is_empty());
        assert!(entry.definition.resources.is_empty());
    }
}
