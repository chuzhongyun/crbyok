//! About page remote configuration DTOs.
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum AboutConfigSource {
    Remote,
    Cache,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct AboutHighlight {
    pub label: String,
    pub value: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct AboutLink {
    pub id: String,
    pub title: String,
    #[serde(default)]
    pub description: String,
    pub action_label: String,
    pub url: String,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct AboutLicenseInfo {
    #[serde(default)]
    pub name: String,
    #[serde(default)]
    pub summary: String,
    #[serde(default)]
    pub attribution: String,
    #[serde(default)]
    pub disclaimer: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct AboutRemoteContent {
    pub schema_version: u32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub updated_at: Option<String>,
    #[serde(default)]
    pub headline: String,
    #[serde(default)]
    pub tagline: String,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub highlights: Vec<AboutHighlight>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub links: Vec<AboutLink>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub license: Option<AboutLicenseInfo>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct AboutConfigResponse {
    pub source: AboutConfigSource,
    pub content: AboutRemoteContent,
}
