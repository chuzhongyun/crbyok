//! GitHub topic discovery. Magpie's feed already resolves GitHub vs npm and
//! classifies each repository. Treat its install targets as untrusted data.
use super::*;
use crate::plugin::{catalog::StaticPluginInfo, magpie::Listing, manifest::parse_version};
use std::collections::HashSet;

const INDEXES: [&str; 2] = [
    "https://usemagpie.ai/api/plugins/tagged",
    "https://raw.githubusercontent.com/magpie-community/plugins/dist/tagged.json",
];

#[derive(Deserialize)]
struct Index {
    version: u32,
    generated: chrono::DateTime<chrono::Utc>,
    plugins: Vec<Tagged>,
}

#[derive(Deserialize, Default)]
pub(super) struct Tagged {
    pub repo: String,
    pub spec: String,
    pub package: String,
    pub version: String,
    #[serde(default)]
    pub name: String,
    #[serde(default)]
    pub description: String,
    #[serde(default)]
    pub stars: u64,
    #[serde(default)]
    pub summary: Option<LocalizedSummary>,
    #[serde(default)]
    pub(super) dir: String,
    #[serde(flatten)]
    pub(super) listing: Listing,
}

pub(super) fn valid_repo(repo: &str) -> bool {
    let Some((owner, name)) = repo.split_once('/') else {
        return false;
    };
    !owner.eq_ignore_ascii_case("magpie-community")
        && !name.ends_with(".git")
        && [owner, name]
            .iter()
            .all(|s| is_safe_github_segment(s) && !matches!(*s, "." | ".."))
}

fn parse(bytes: &[u8]) -> Result<Vec<Tagged>> {
    let index: Index = serde_json::from_slice(bytes)?;
    if index.version != 1
        || index.plugins.is_empty()
        || chrono::Utc::now() - index.generated > chrono::Duration::hours(48)
    {
        return Err(Error::Provider("outdated Magpie topic index".into()));
    }
    Ok(index.plugins)
}

pub(super) async fn fetch(
    client: &reqwest::Client,
    enabled: bool,
) -> (Vec<Tagged>, Option<String>) {
    if !enabled {
        return (vec![], None);
    }
    for url in INDEXES {
        if let Ok(Ok(bytes)) =
            tokio::time::timeout(Duration::from_secs(10), download_limited(client, url, None)).await
        {
            if let Ok(items) = parse(&bytes) {
                return (items, None);
            }
        }
    }
    super::github::search(client).await
}

pub(super) fn merge(
    catalog: &mut RemotePluginCatalog,
    mut tagged: Vec<Tagged>,
    installed: &[StaticPluginInfo],
) {
    let mut seen: HashSet<_> = catalog.items.iter().map(|item| item.id.clone()).collect();
    let installed: HashMap<_, _> = installed.iter().map(|i| (&i.manifest.id, i)).collect();
    tagged.sort_by_key(|t| std::cmp::Reverse(t.stars));
    for t in tagged {
        if !t.listing.provider()
            || !valid_repo(&t.repo)
            || validate_npm_package_name(&t.package).is_err()
            || parse_version(&t.version).is_none()
        {
            continue;
        }
        let registry_url = format!("https://github.com/{}", t.repo);
        let download_url = if t.spec == t.package {
            None
        } else if t.spec == format!("github:{}", t.repo) && t.dir.is_empty() {
            Some(t.spec)
        } else {
            continue;
        };
        let id = community_plugin_id(&t.package);
        if seen.contains(&id) {
            continue;
        }
        let installed_version = if let Some(info) = installed.get(&id) {
            // A slug alone is not an update identity: package scopes and
            // unrelated GitHub forks can produce the same local id.
            let Some(meta) = PluginSourceMeta::read(&info.directory) else {
                continue;
            };
            let matches = if let Some(spec) = &download_url {
                meta.registry_url
                    .as_deref()
                    .is_some_and(|r| r.eq_ignore_ascii_case(spec))
            } else {
                meta.package_name.as_deref() == Some(t.package.as_str())
                    && !meta
                        .registry_url
                        .as_deref()
                        .is_some_and(|s| s.starts_with("github:"))
            };
            if !matches || info.kind != PluginKind::Opencode {
                continue;
            }
            Some(info.manifest.version.clone())
        } else {
            None
        };
        seen.insert(id.clone());
        let status = match &installed_version {
            None => RemotePluginInstallStatus::NotInstalled,
            Some(v) if version_greater(&t.version, v) => RemotePluginInstallStatus::UpdateAvailable,
            Some(_) => RemotePluginInstallStatus::UpToDate,
        };
        let (zh, en) = t.summary.map(|s| (s.zh, s.en)).unwrap_or_default();
        catalog.items.push(RemotePluginItem {
            id,
            name: if t.name.trim().is_empty() {
                t.package.clone()
            } else {
                t.name
            },
            source: PluginSourceKind::Community,
            kind: PluginKind::Opencode,
            version: Some(t.version),
            installed_version,
            status,
            summary_zh: zh,
            summary_en: en.or_else(|| (!t.description.is_empty()).then_some(t.description)),
            author: Some(t.repo),
            icon_url: None,
            providers: vec![],
            package_name: Some(t.package),
            download_url,
            sha256: None,
            min_app_version: None,
            registry_url,
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::{json, Value};
    fn catalog() -> RemotePluginCatalog {
        RemotePluginCatalog {
            items: vec![],
            errors: vec![],
        }
    }
    fn item(name: &str) -> Value {
        json!({"repo":format!("alice/{name}"),"spec":format!("github:alice/{name}"),"package":name,"version":"1.2.3","name":name,"stars":3})
    }
    #[test]
    fn only_installable_providers_and_exact_specs() {
        let mut plugins = vec![item("git-provider")];
        let mut npm = item("published");
        npm["spec"] = json!("published");
        npm["summary"] = json!({"zh":"示例"});
        plugins.push(npm);
        for k in [
            "middleware",
            "agent",
            "page",
            "hooks",
            "tools",
            "privacy",
            "future",
        ] {
            let mut bad = item(k);
            bad["kind"] = json!(k);
            plugins.push(bad)
        }
        for (field, value) in [
            ("toolKind", json!(true)),
            ("spec", json!("/tmp/path")),
            ("package", json!("/local")),
            ("repo", json!("../bad")),
            ("dir", json!("sub")),
        ] {
            let mut bad = item(field);
            bad[field] = value;
            plugins.push(bad)
        }
        let mut data = json!({"version":1,"generated":chrono::Utc::now(),"plugins":plugins});
        let entries = parse(&serde_json::to_vec(&data).unwrap()).unwrap();
        let mut result = catalog();
        merge(&mut result, entries, &[]);
        assert_eq!(result.items.len(), 2);
        assert_eq!(
            result.items[0].download_url.as_deref(),
            Some("github:alice/git-provider")
        );
        assert_eq!(result.items[1].summary_zh.as_deref(), Some("示例"));
        assert_eq!(result.items[1].download_url, None);
        merge(
            &mut result,
            parse(&serde_json::to_vec(&data).unwrap()).unwrap(),
            &[],
        );
        assert_eq!(result.items.len(), 2);
        data["generated"] = json!("2020-01-01T00:00:00Z");
        assert!(parse(&serde_json::to_vec(&data).unwrap()).is_err());
    }

    #[tokio::test]
    async fn disabled_community_does_not_search() {
        let (entries, warning) = fetch(&reqwest::Client::new(), false).await;
        assert!(entries.is_empty() && warning.is_none());
    }

    #[tokio::test]
    #[ignore = "requires the live Magpie discovery service"]
    async fn live_topic_feed() {
        let client = reqwest::Client::builder()
            .timeout(FETCH_TIMEOUT)
            .build()
            .unwrap();
        let mut result = catalog();
        let entries = parse(&download_limited(&client, INDEXES[0], None).await.unwrap()).unwrap();
        let count = entries.len();
        merge(&mut result, entries, &[]);
        eprintln!(
            "{} tagged repositories, {} distinct provider cards",
            count,
            result.items.len()
        );
        assert!(result.items.iter().any(|i| i.download_url.is_some()));
        assert!(result.items.iter().any(|i| i.download_url.is_none()));
    }
}
