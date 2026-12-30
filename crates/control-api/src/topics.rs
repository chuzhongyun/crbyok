//! Change topics used for frontend cache invalidation.
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

/// A domain whose cached data becomes stale after a mutation.
///
/// The generated TypeScript client exposes these as query-key prefixes, so a
/// mutation invalidates exactly the lists that can change instead of refreshing
/// the whole application.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum ChangeTopic {
    Meta,
    Models,
    Calls,
    Settings,
    Storage,
    Plugins,
    Harness,
    Remote,
}

impl ChangeTopic {
    pub const fn key(self) -> &'static str {
        match self {
            Self::Meta => "meta",
            Self::Models => "models",
            Self::Calls => "calls",
            Self::Settings => "settings",
            Self::Storage => "storage",
            Self::Plugins => "plugins",
            Self::Harness => "harness",
            Self::Remote => "remote",
        }
    }
}
