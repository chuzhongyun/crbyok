fn main() {
    let manifest = tauri_build::AppManifest::new().commands(&[
        "set_dock_icon_visibility",
        "backend_status",
        "retry_backend",
        "check_portable_update",
        "install_portable_update",
    ]);
    tauri_build::try_build(tauri_build::Attributes::new().app_manifest(manifest))
        .expect("failed to build Tauri application")
}
