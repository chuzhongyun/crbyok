//! Owns filesystem plugin discovery, sandboxed workers, and plugin providers.
mod asset;
mod browsers;
mod builtin;
mod catalog;
mod data;
mod definition;
mod descriptor;
mod installation;
pub(crate) mod invoke;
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
