use crbyok_server::{
    cursor::remote_host::RemoteHostRpc,
    local_app::CursorHarness,
    network::NetworkClients,
    plugin::{PluginRegistry, PluginRuntime},
    remote::{web, RemoteService},
    secrets::{MemoryVault, SecretVault, REMOTE_IDENTITY_KEY_ACCOUNT},
    storage::{RemoteRelayMode, Store},
};
use std::sync::Arc;

#[test]
fn enabling_web_is_always_explicit_and_does_not_override_direct_only() {
    for mode in [
        RemoteRelayMode::DirectOnly,
        RemoteRelayMode::Auto,
        RemoteRelayMode::Custom,
    ] {
        assert!(web::check_consent(mode, false).is_err());
        assert_eq!(
            web::check_consent(mode, true).is_ok(),
            mode != RemoteRelayMode::DirectOnly
        );
    }
}

#[tokio::test]
async fn web_only_offline_restart_and_shutdown_are_independent_from_native() {
    // This integration-test binary uses only an isolated, closed loopback port.
    std::env::set_var("CRBYOK_WEB_REMOTE_ORIGIN", "https://127.0.0.1:1");
    let vault = Arc::new(MemoryVault::default());
    let dir = tempfile::tempdir().unwrap();
    let store = Store::connect_with_vault(
        &format!("sqlite://{}", dir.path().join("test.db").display()),
        vault.clone(),
    )
    .await
    .unwrap();
    let plugins = PluginRegistry::managed(
        store.clone(),
        PluginRuntime::managed().unwrap(),
        "2.0.6".into(),
    )
    .unwrap();
    let clients = NetworkClients::new(store.clone());
    let harness =
        CursorHarness::new(store.clone(), Some(plugins.clone()), clients.clone()).unwrap();
    let service = RemoteService::new(
        store.clone(),
        plugins,
        clients,
        harness,
        RemoteHostRpc::default(),
    );
    service.reconcile_on_startup().await;
    assert!(!service.web_status().await.unwrap().enabled);
    assert!(service.set_web_enabled(true, false).await.is_err());
    let native = service.settings().await.unwrap();
    assert!(service.set_web_enabled(true, true).await.is_err());
    assert_eq!(service.settings().await.unwrap(), native);
    assert!(vault.get(REMOTE_IDENTITY_KEY_ACCOUNT).unwrap().is_none());
    vault.set("remote/web_identity_v1", "retired").unwrap();
    service.shutdown().await;
    service.reconcile_on_startup().await;
    assert!(vault.get("remote/web_identity_v1").unwrap().is_none());
    assert!(!service.web_status().await.unwrap().enabled);
    assert!(service.start_web_login().await.is_err());
    assert!(service.web_status().await.unwrap().binding.is_none());
    assert_eq!(service.settings().await.unwrap(), native);
    service.shutdown().await;
}
