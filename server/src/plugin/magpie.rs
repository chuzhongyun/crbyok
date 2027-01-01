//! Magpie's manifestKind rules. The host format (OpenCode/native) is separate
//! from what a plugin contributes. Never execute a package to classify it.
use crate::{Error, Result};
use serde::Deserialize;
use serde_json::Value;

#[derive(Debug, Default, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub(super) enum Kind {
    #[default]
    #[serde(alias = "")]
    Provider,
    Middleware,
    Agent,
    Page,
    Hooks,
    Tools,
    Privacy,
    #[serde(other)]
    Unknown,
}

#[derive(Debug, Default, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub(super) struct Listing {
    kind: Kind,
    tool_kind: bool,
}

impl Listing {
    pub fn provider(&self) -> bool {
        self.kind == Kind::Provider && !self.tool_kind
    }
}

#[derive(Debug, Default, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub(super) struct Package {
    pub main: String,
    exports: Value,
    keywords: Value,
    magpie: Value,
    #[serde(flatten)]
    listing: Listing,
}

fn nonempty(v: &Value) -> bool {
    v.as_str().is_some_and(|s| !s.trim().is_empty())
}

fn export_entry(value: &Value) -> Option<&str> {
    if let Some(s) = value.as_str() {
        return (!s.is_empty()).then_some(s);
    }
    let map = value.as_object()?;
    if let Some(dot) = map.get(".") {
        return export_entry(dot);
    }
    ["bun", "import", "default", "node", "require"]
        .iter()
        .find_map(|key| export_entry(map.get(*key)?))
}

impl Package {
    pub fn entry(&self) -> &str {
        export_entry(&self.exports).unwrap_or_else(|| {
            if self.main.trim().is_empty() {
                "index.js"
            } else {
                &self.main
            }
        })
    }

    fn keyword(&self, word: &str) -> bool {
        self.keywords.as_array().is_some_and(|list| {
            list.iter()
                .filter_map(Value::as_str)
                .any(|s| s.trim().eq_ignore_ascii_case(word))
        })
    }

    fn kind(&self) -> Kind {
        use Kind::*;
        let m = &self.magpie;
        let runs = !self.main.trim().is_empty() || !self.exports.is_null();
        if !self.listing.provider()
            || m.get("kind")
                .is_some_and(|v| !matches!(v.as_str(), Some("" | "provider")))
        {
            return Unknown;
        }
        if !runs && nonempty(&m["middleware"]) {
            return Middleware;
        }
        if nonempty(&m["agent"]) {
            return Agent;
        }
        if nonempty(&m["page"]["file"]) && (!runs || self.keyword("magpie-page")) {
            return Page;
        }
        if !runs && nonempty(&m["hooks"]) {
            return Hooks;
        }
        if !runs && (!m["privacyModels"].is_null() || !m["privacyRules"].is_null()) {
            return Privacy;
        }
        if runs && self.keyword("magpie-tools") {
            return Tools;
        }
        Provider
    }

    pub fn require_provider(&self) -> Result<()> {
        let kind = self.kind();
        if kind != Kind::Provider {
            return Err(Error::Config(format!(
                "only provider plugins are supported (Magpie: {kind:?})"
            )));
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    #[test]
    fn uses_host_entry_and_magpie_precedence() {
        use Kind::*;
        for (value, expected) in [
            (json!({"magpie":{"middleware":"a"}}), Middleware),
            (json!({"main":"a","magpie":{"middleware":"b"}}), Provider),
            (json!({"main":"a","magpie":{"agent":"b"}}), Agent),
            (json!({"magpie":{"page":{"file":"ui.html"}}}), Page),
            (
                json!({"main":"a","magpie":{"page":{"file":"ui.html"}}}),
                Provider,
            ),
            (
                json!({"main":"a","keywords":["MAGPIE-PAGE"],"magpie":{"page":{"file":"ui.html"}}}),
                Page,
            ),
            (json!({"magpie":{"hooks":"a"}}), Hooks),
            (
                json!({"exports":"./a.js","keywords":[" magpie-tools "]}),
                Tools,
            ),
            (
                json!({"magpie":{"privacyModels":{"command":"model"}}}),
                Privacy,
            ),
            (
                json!({"magpie":{"privacyRules":{"command":"rules","categories":["name"]}}}),
                Privacy,
            ),
            (json!({"main":"a","magpie":{"hooks":"settings"}}), Provider),
        ] {
            assert_eq!(
                serde_json::from_value::<Package>(value).unwrap().kind(),
                expected
            );
        }
    }
}

#[test]
fn checks_extracted_package_including_exports_and_mixed_manifests() {
    use super::manifest::load_opencode_manifest;
    let root = tempfile::tempdir().unwrap();
    let path = root.path().join("package.json");
    std::fs::write(root.path().join("entry.mjs"), "").unwrap();
    let mut manifest = serde_json::json!({"name":"demo","version":"1.0.0","exports":{".":{"import":"./entry.mjs"}}});
    std::fs::write(&path, manifest.to_string()).unwrap();
    assert_eq!(
        load_opencode_manifest(root.path(), None).unwrap().entry,
        "entry.mjs"
    );
    manifest["magpie"] = serde_json::json!({"agent":"./entry.mjs"});
    std::fs::write(&path, manifest.to_string()).unwrap();
    assert!(load_opencode_manifest(root.path(), None).is_err());
    manifest["magpie"] = serde_json::json!({});
    manifest["keywords"] = serde_json::json!(["magpie-tools"]);
    std::fs::write(&path, manifest.to_string()).unwrap();
    assert!(load_opencode_manifest(root.path(), None).is_err());
}
