//! Tauri v2 Mobile library entry point exposing `crates/remote-link` + `iroh` to the React UI.
mod client;
mod device_name;
mod discovery;
mod store;
mod subscription;

use remote_protocol::{LinkFileEntry, LinkGitDiff, LinkSkill};
use serde_json::{json, Value};
use tauri::{Manager, State};

use crate::{
    client::{ActiveConnectionStatus, MobileLinkClient, PendingPairingSession},
    discovery::{LanDiscovery, NearbyComputer},
    store::{MobileStore, OfflineComputerCache, PairedComputer},
};

struct MobileAppState {
    client: MobileLinkClient,
    discovery: LanDiscovery,
}

#[tauri::command]
fn mobile_identity(state: State<'_, MobileAppState>) -> Value {
    json!({
        "device_id": state.client.device_id(),
        "fingerprint": state.client.fingerprint(),
    })
}

#[tauri::command]
fn list_computers(state: State<'_, MobileAppState>) -> Vec<PairedComputer> {
    state.client.list_computers()
}

#[tauri::command]
fn list_nearby_computers(state: State<'_, MobileAppState>) -> Vec<NearbyComputer> {
    state.discovery.list()
}

#[tauri::command]
async fn remove_computer(
    revoke: bool,
    state: State<'_, MobileAppState>,
    device_id: String,
) -> Result<(), String> {
    state.client.remove_computer(&device_id, revoke).await
}

#[tauri::command]
async fn begin_pairing(
    state: State<'_, MobileAppState>,
    uri: Option<String>,
    nearby_pubkey_b64url: Option<String>,
    nearby_addrs: Option<Vec<String>>,
    phone_name: String,
) -> Result<PendingPairingSession, String> {
    tokio::time::timeout(
        std::time::Duration::from_secs(30),
        state.client.begin_pairing(
            uri,
            nearby_pubkey_b64url,
            nearby_addrs.unwrap_or_default(),
            phone_name,
        ),
    )
    .await
    .map_err(|_| "pairing timed out")?
}

#[tauri::command]
async fn finish_pairing(
    state: State<'_, MobileAppState>,
    accept: bool,
) -> Result<PairedComputer, String> {
    state.client.finish_pairing(accept).await
}

#[tauri::command]
async fn connect_computer(
    state: State<'_, MobileAppState>,
    device_id: String,
    phone_name: String,
) -> Result<ActiveConnectionStatus, String> {
    let mut extra_addrs = Vec::new();
    if let Ok(target_key) = remote_link::identity::parse_public_key_hex(&device_id) {
        for pc in state.discovery.list() {
            if let Ok(key) = remote_link::identity::parse_public_key_b64url(&pc.public_key_b64url) {
                if key == target_key {
                    extra_addrs.extend(pc.addrs);
                }
            }
        }
    }
    tokio::time::timeout(
        std::time::Duration::from_secs(45),
        state
            .client
            .connect_computer(&device_id, phone_name, extra_addrs),
    )
    .await
    .map_err(|_| "desktop connection timed out")?
}

#[tauri::command]
async fn disconnect_computer(state: State<'_, MobileAppState>) -> Result<(), String> {
    state.client.disconnect_all().await;
    Ok(())
}

#[tauri::command]
async fn connection_status(
    state: State<'_, MobileAppState>,
) -> Result<ActiveConnectionStatus, String> {
    Ok(state.client.connection_status().await)
}

#[tauri::command]
async fn set_away(state: State<'_, MobileAppState>, away: bool) -> Result<(), String> {
    let _ = state.client.request("away", json!({ "away": away })).await;
    Ok(())
}

#[tauri::command]
async fn session_action(
    state: State<'_, MobileAppState>,
    connection_id: u64,
    method: String,
    params: Value,
) -> Result<Value, String> {
    match method.as_str() {
        "open" | "close" | "history" | "earlier" | "answer" | "stop" | "cancelQueued" | "keep"
        | "undo" | "send" | "sendWithImages" | "receipt" | "openInIde" | "organize"
        | "watchOutput" | "unwatchOutput" | "stopTask" => {
            state
                .client
                .request_on(Some(connection_id), &method, params)
                .await
        }
        _ => Err("unsupported session action".into()),
    }
}

#[tauri::command]
fn cache_enabled(state: State<'_, MobileAppState>) -> bool {
    state.client.cache_enabled()
}

#[tauri::command]
fn configure_cache(state: State<'_, MobileAppState>, enabled: bool) -> Result<(), String> {
    state.client.configure_cache(enabled)
}

#[tauri::command]
fn load_offline_cache(state: State<'_, MobileAppState>, device_id: String) -> OfflineComputerCache {
    state.client.load_offline_cache(&device_id)
}

#[tauri::command]
async fn launch_cursor(state: State<'_, MobileAppState>) -> Result<Value, String> {
    state.client.launch_cursor().await
}

#[tauri::command]
async fn list_workspace_files(
    state: State<'_, MobileAppState>,
    workspace: String,
    path: String,
) -> Result<Vec<LinkFileEntry>, String> {
    state.client.list_files(&workspace, &path).await
}

#[tauri::command]
async fn read_workspace_file(
    state: State<'_, MobileAppState>,
    workspace: String,
    path: String,
) -> Result<Value, String> {
    state.client.read_file(&workspace, &path).await
}

#[tauri::command]
async fn read_workspace_image(
    state: State<'_, MobileAppState>,
    workspace: String,
    path: String,
) -> Result<Value, String> {
    state.client.read_image(&workspace, &path).await
}

#[tauri::command]
async fn search_workspace_files(
    state: State<'_, MobileAppState>,
    workspace: String,
    query: String,
) -> Result<Vec<LinkFileEntry>, String> {
    state.client.search_files(&workspace, &query).await
}

#[tauri::command]
async fn list_skills(
    state: State<'_, MobileAppState>,
    client: Option<String>,
) -> Result<Vec<LinkSkill>, String> {
    state.client.list_skills(client).await
}

#[tauri::command]
async fn workspace_git_diff(
    state: State<'_, MobileAppState>,
    workspace: String,
    path: Option<String>,
) -> Result<LinkGitDiff, String> {
    state.client.git_diff(&workspace, path).await
}

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    tauri::Builder::default()
        .plugin(tauri_plugin_deep_link::init())
        .setup(|app| {
            let data_dir = app.path().app_data_dir().unwrap_or_else(|_| {
                dirs::data_local_dir()
                    .unwrap_or_else(std::env::temp_dir)
                    .join("crbyok-mobile")
            });
            let store = MobileStore::new(data_dir);
            let handle = app.handle().clone();
            let client = MobileLinkClient::new(store, Some(handle.clone()))?;
            let discovery = LanDiscovery::start(handle);
            app.manage(MobileAppState { client, discovery });

            #[cfg(target_os = "ios")]
            if let Some(window) = app.get_webview_window("main") {
                let _ = window.with_webview(|wv| unsafe {
                    use objc2::{msg_send, runtime::AnyObject};
                    let webview = wv.inner() as *mut AnyObject;
                    if !webview.is_null() {
                        let scroll_view: *mut AnyObject = msg_send![webview, scrollView];
                        if !scroll_view.is_null() {
                            // UIScrollViewContentInsetAdjustmentNever = 2 so CSS
                            // `env(safe-area-inset-*)` owns top/bottom safe areas edge-to-edge.
                            let _: () =
                                msg_send![scroll_view, setContentInsetAdjustmentBehavior: 2isize];
                        }
                    }
                });
            }

            Ok(())
        })
        .invoke_handler(tauri::generate_handler![
            device_name::local_device_name,
            mobile_identity,
            list_computers,
            list_nearby_computers,
            remove_computer,
            begin_pairing,
            finish_pairing,
            connect_computer,
            disconnect_computer,
            connection_status,
            load_offline_cache,
            set_away,
            session_action,
            cache_enabled,
            configure_cache,
            load_offline_cache,
            launch_cursor,
            list_workspace_files,
            read_workspace_file,
            read_workspace_image,
            search_workspace_files,
            workspace_git_diff,
            list_skills,
        ])
        .run(tauri::generate_context!())
        .expect("error while running CR BYOK mobile application");
}
