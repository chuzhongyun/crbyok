fn main() {
    let manifest = tauri_build::AppManifest::new().commands(&[
        "set_dock_icon_mode",
        "backend_status",
        "retry_backend",
        "refresh_control_session",
        "antigravity_accounts",
        "agent_status",
        "agent_connect",
        "agent_action",
        "check_portable_update",
        "install_portable_update",
    ]);
    tauri_build::try_build(tauri_build::Attributes::new().app_manifest(manifest))
        .expect("failed to build Tauri application")
}
