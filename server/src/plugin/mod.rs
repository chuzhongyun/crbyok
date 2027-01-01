//! Owns filesystem plugin discovery, sandboxed workers, and plugin providers.
pub mod agent;
mod asset;
mod browsers;
mod builtin;
mod catalog;
mod data;
mod definition;
mod descriptor;
mod installation;
pub(crate) mod invoke;
mod magpie;
mod manifest;
pub mod marketplace;
mod oauth_callback;
mod oauth_session;
mod protocol;
mod registry;
pub(crate) mod routing;
mod runtime;
mod scheduler;
mod state;
mod wire;
mod worker;
mod worker_pool;

pub use browsers::DetectedBrowser;
pub use descriptor::{
    parse_model_id, PluginDescriptor, PluginModelDescriptor, PluginProviderDescriptor,
    PluginResourceDescriptor, PluginResourceView, ADAPTER_ID_PREFIX,
};
pub use manifest::{PluginKind, PluginSourceKind};
pub use marketplace::{
    InstallRemotePluginInput, InstallRemotePluginResult, PluginInstallPhase, PluginInstallProgress,
    RemotePluginCatalog, RemotePluginInstallStatus, RemotePluginItem,
};
pub use oauth_session::{OAuthBeginResponse, OAuthPollResponse};
pub use registry::{ImportResponse, PluginModelReadiness, PluginRegistry};
pub use runtime::{PluginRuntime, PluginRuntimePhase, PluginRuntimeState, PluginRuntimeStatus};
pub use state::{PluginSettingsPatch, ResourceConcurrencySetting};

/// Windows 下阻止 Deno 子进程弹出控制台窗口(CREATE_NO_WINDOW)。
#[cfg(windows)]
fn detach_console(command: &mut tokio::process::Command) {
    command.creation_flags(0x0800_0000);
}

#[cfg(not(windows))]
fn detach_console(_command: &mut tokio::process::Command) {}

/// ChatGPT plan consent is for this local app and its connected coding clients.
/// Do not publish it through the general API, including via a routing group.
pub(crate) fn allowed_for_external_api(model_id: &str) -> bool {
    agent::Kind::selection(model_id).is_none()
        && !parse_model_id(model_id)
            .is_some_and(|(plugin, _, _)| agent::Kind::from_id(plugin).is_some())
}

#[test]
fn chatgpt_plan_is_local_only() {
    assert!(!allowed_for_external_api("app-server:codex:test"));
    assert!(!allowed_for_external_api("acp:antigravity:test"));
    assert!(!allowed_for_external_api(
        "plugin:dev.crbyok.codex-plan/codex-plan/test"
    ));
    assert!(allowed_for_external_api(
        "plugin:dev.crbyok.examples.codex-auth/codex/test"
    ));
    assert!(allowed_for_external_api("ordinary-model"));
}
