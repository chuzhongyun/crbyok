use std::{
    process::ExitCode,
    sync::{
        atomic::{AtomicBool, Ordering},
        Mutex,
    },
    time::Duration,
};

use axum::{
    extract::{Extension, Json},
    http::StatusCode,
    routing::post,
    Router,
};
#[cfg(target_os = "macos")]
use tauri::ActivationPolicy;
use tauri::{
    ipc::CapabilityBuilder, webview::Color, AppHandle, Manager, RunEvent, WebviewUrl,
    WebviewWindow, WebviewWindowBuilder,
};
use tauri_plugin_opener::OpenerExt;

use crbyok_server::{
    storage::{DockIconMode, Store},
    App, Config,
};

use crate::backend::BackendTracker;
use crate::startup::{self, StartupDiagnostics};
use crate::supervisor::Supervisor;
use crate::tray;

pub(crate) const MAIN_WINDOW_LABEL: &str = "main";
const AUTOSTART_ARG: &str = "--autostart";
/// Grace given to the backend to finish in-flight work on explicit Quit.
const SHUTDOWN_GRACE: Duration = Duration::from_secs(11);

pub(crate) struct DesktopRuntime {
    pub(crate) backend: BackendTracker,
    lifecycle: Mutex<Lifecycle>,
    exiting: AtomicBool,
    /// Set once the main window exists, so a late backend start does not
    /// reopen a window the user closed while it was still loading.
    window_opened: AtomicBool,
    #[cfg(target_os = "macos")]
    dock_icon_mode: Mutex<DockIconMode>,
    #[cfg(target_os = "macos")]
    applied_dock_policy: Mutex<DockActivationPolicy>,
    #[cfg(target_os = "macos")]
    dock_policy_updates: tokio::sync::Mutex<()>,
}

#[cfg(target_os = "macos")]
impl DesktopRuntime {
    fn dock_icon_mode(&self) -> DockIconMode {
        *self
            .dock_icon_mode
            .lock()
            .expect("dock_icon_mode lock poisoned")
    }

    fn set_cached_dock_icon_mode(&self, mode: DockIconMode) {
        *self
            .dock_icon_mode
            .lock()
            .expect("dock_icon_mode lock poisoned") = mode;
    }
}

/// Backend-owned handles that only exist once startup has produced them.
#[derive(Default)]
struct Lifecycle {
    supervisor: Option<Supervisor>,
    store: Option<Store>,
    plugins: Option<crbyok_server::plugin::PluginRegistry>,
    /// Kept so an expired WebView session can be re-minted without
    /// restarting the backend.
    control_auth: Option<crbyok_server::control::ControlAuth>,
}

/// Permissions of the main window. The window loads the packaged app origin,
/// so these are granted locally and never to every loopback port.
const MAIN_WINDOW_PERMISSIONS: &[&str] = &[
    "core:default",
    "core:window:allow-start-dragging",
    "core:window:allow-minimize",
    "core:window:allow-toggle-maximize",
    "core:window:allow-is-maximized",
    "core:window:allow-close",
    "allow-set-dock-icon-mode",
    "allow-check-portable-update",
    "allow-install-portable-update",
    "allow-backend-status",
    "allow-retry-backend",
    "allow-refresh-control-session",
    "allow-antigravity-accounts",
    "allow-agent-status",
    "allow-agent-connect",
    "allow-agent-action",
    "clipboard-manager:allow-write-text",
    "autostart:default",
    "process:allow-restart",
    "updater:default",
];

// On macOS generate_context! embeds a single Info.plist symbol per binary.
fn app_context() -> tauri::Context<tauri::Wry> {
    tauri::generate_context!()
}

fn main_window_capability() -> CapabilityBuilder {
    MAIN_WINDOW_PERMISSIONS.iter().fold(
        CapabilityBuilder::new("main-window").window(MAIN_WINDOW_LABEL),
        |capability, permission| capability.permission(*permission),
    )
}

#[derive(serde::Deserialize)]
struct OpenExternalUrlRequest {
    url: String,
}

fn open_external_url(app: &AppHandle, url: &str) -> std::result::Result<(), String> {
    let parsed = url::Url::parse(url).map_err(|error| format!("invalid URL: {error}"))?;
    if !matches!(parsed.scheme(), "http" | "https") || parsed.host_str().is_none() {
        return Err("only absolute HTTP and HTTPS URLs are allowed".into());
    }

    app.opener()
        .open_url(parsed.as_str(), None::<&str>)
        .map_err(|error| format!("failed to open URL: {error}"))
}

async fn open_external_url_handler(
    Extension(app): Extension<AppHandle>,
    Json(request): Json<OpenExternalUrlRequest>,
) -> std::result::Result<StatusCode, (StatusCode, String)> {
    open_external_url(&app, &request.url)
        .map(|_| StatusCode::NO_CONTENT)
        .map_err(|error| (StatusCode::BAD_REQUEST, error))
}

async fn open_data_dir_handler(
    Extension(app): Extension<AppHandle>,
) -> std::result::Result<StatusCode, (StatusCode, String)> {
    let dir = crbyok_server::config::managed_data_dir()
        .map_err(|error| (StatusCode::INTERNAL_SERVER_ERROR, error.to_string()))?;
    app.opener()
        .open_path(dir.to_string_lossy().as_ref(), None::<&str>)
        .map(|_| StatusCode::NO_CONTENT)
        .map_err(|error| (StatusCode::INTERNAL_SERVER_ERROR, error.to_string()))
}

async fn open_logs_dir(
    Extension(app): Extension<AppHandle>,
) -> std::result::Result<StatusCode, StatusCode> {
    let error = StatusCode::INTERNAL_SERVER_ERROR;
    let path = crbyok_server::config::managed_data_dir()
        .map_err(|_| error)?
        .join("logs");
    std::fs::create_dir_all(&path).map_err(|_| error)?;
    let meta = std::fs::symlink_metadata(&path).map_err(|_| error)?;
    if !meta.is_dir() {
        return Err(error);
    }
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        if meta.file_attributes() & 0x400 != 0 {
            return Err(error);
        }
    }
    app.opener()
        .open_path(path.to_str().ok_or(error)?, None::<&str>)
        .map_err(|_| error)?;
    Ok(StatusCode::NO_CONTENT)
}

fn desktop_api_router(app: AppHandle) -> Router {
    Router::new()
        .route(
            "/__byok-api__/api/v2/desktop/open-logs-dir",
            post(open_logs_dir),
        )
        .route(
            "/__byok-api__/api/v2/desktop/open-external-url",
            post(open_external_url_handler),
        )
        .route(
            "/__byok-api__/api/v2/desktop/open-data-dir",
            post(open_data_dir_handler),
        )
        .layer(Extension(app))
}

fn preview_scope() -> Option<u64> {
    use std::hash::{DefaultHasher, Hash, Hasher};
    if [
        "CRBYOK_DATABASE_URL",
        "CRBYOK_CONFIG_DATABASE_URL",
        "CRBYOK_RUNTIME_DATABASE_URL",
        "CRBYOK_RUN_MODE",
    ]
    .iter()
    .any(|key| std::env::var_os(key).is_some())
    {
        return None;
    }
    let path = crbyok_server::config::config_db_path().ok()?;
    let created = path.parent()?.metadata().ok()?.created().ok()?;
    let mut hash = DefaultHasher::new();
    path.hash(&mut hash);
    created.hash(&mut hash);
    Some(hash.finish())
}

fn create_main_window(app: &AppHandle, hash_route: Option<&str>) -> tauri::Result<WebviewWindow> {
    // The window paints the packaged assets right away. The backend binds its
    // listener in a background task and is reached over
    // `http://127.0.0.1:<port>` once ready.
    let entry = match hash_route {
        Some(route) if !route.is_empty() => format!("index.html{route}"),
        _ => "index.html".to_owned(),
    };
    let builder = WebviewWindowBuilder::new(app, MAIN_WINDOW_LABEL, WebviewUrl::App(entry.into()))
        .title("CR BYOK")
        .inner_size(1024.0, 820.0)
        .prevent_overflow_with_margin(tauri::LogicalSize::new(32.0, 32.0))
        .min_inner_size(820.0, 558.0)
        .center()
        .background_color(Color(20, 20, 20, 255))
        .decorations(cfg!(target_os = "macos"))
        .shadow(true)
        .resizable(true)
        .visible(false);

    // Keep the preview scoped to this installation, including custom data roots.
    // Never expose a filesystem path, credentials or a control session to the page.
    let builder = if let Some(scope) = preview_scope() {
        builder.initialization_script(format!("window.__previewScope='{scope:x}'"))
    } else {
        builder
    };

    #[cfg(target_os = "macos")]
    let builder = builder
        .title_bar_style(tauri::TitleBarStyle::Overlay)
        .hidden_title(true);

    builder.build()
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum DockActivationPolicy {
    Regular,
    Accessory,
}

fn dock_activation_policy(mode: DockIconMode, has_open_window: bool) -> DockActivationPolicy {
    match mode {
        DockIconMode::Always => DockActivationPolicy::Regular,
        DockIconMode::HideWhenClosed => {
            if has_open_window {
                DockActivationPolicy::Regular
            } else {
                DockActivationPolicy::Accessory
            }
        }
        DockIconMode::Never => DockActivationPolicy::Accessory,
    }
}

#[cfg(target_os = "macos")]
fn apply_dock_activation_policy(
    app: &AppHandle,
    mode: DockIconMode,
    has_open_window: bool,
) -> tauri::Result<()> {
    let policy = dock_activation_policy(mode, has_open_window);
    let runtime = app.state::<DesktopRuntime>();
    let mut applied = runtime
        .applied_dock_policy
        .lock()
        .expect("applied_dock_policy lock poisoned");
    if *applied == policy {
        return Ok(());
    }
    let activation_policy = match policy {
        DockActivationPolicy::Regular => ActivationPolicy::Regular,
        DockActivationPolicy::Accessory => ActivationPolicy::Accessory,
    };
    // macOS can report Regular while the Dock still has no tile after
    // starting as an accessory. Update the Dock alongside the app policy.
    app.set_dock_visibility(policy == DockActivationPolicy::Regular)?;
    app.set_activation_policy(activation_policy)?;
    *applied = policy;
    Ok(())
}

#[cfg(target_os = "macos")]
async fn apply_dock_icon_mode(
    app: &AppHandle,
    mode: DockIconMode,
) -> std::result::Result<(), String> {
    let (sender, receiver) = tokio::sync::oneshot::channel();
    let callback_app = app.clone();
    app.run_on_main_thread(move || {
        // A window may have closed or reopened while this callback was queued.
        let has_open_window = callback_app.get_webview_window(MAIN_WINDOW_LABEL).is_some();
        let result = apply_dock_activation_policy(&callback_app, mode, has_open_window);
        if result.is_ok() {
            callback_app
                .state::<DesktopRuntime>()
                .set_cached_dock_icon_mode(mode);
        }
        let _ = sender.send(result);
    })
    .map_err(|error| format!("failed to dispatch the Dock icon setting: {error}"))?;
    receiver
        .await
        .map_err(|_| "the Dock icon setting was not applied".to_owned())?
        .map_err(|error| format!("failed to apply the Dock icon setting: {error}"))
}

#[tauri::command]
async fn set_dock_icon_mode(app: AppHandle, mode: DockIconMode) -> std::result::Result<(), String> {
    #[cfg(target_os = "macos")]
    {
        let runtime = app.state::<DesktopRuntime>();
        let _update = runtime.dock_policy_updates.lock().await;
        let store = runtime
            .lifecycle
            .lock()
            .expect("lifecycle lock poisoned")
            .store
            .clone()
            .ok_or_else(|| "the local service is still starting".to_owned())?;
        let previous = store
            .desktop_settings()
            .await
            .map_err(|error| format!("failed to read the Dock icon setting: {error}"))?
            .dock_icon_mode;

        store
            .set_dock_icon_mode(mode)
            .await
            .map_err(|error| format!("failed to save the Dock icon setting: {error}"))?;
        if let Err(policy_error) = apply_dock_icon_mode(&app, mode).await {
            let rollback = store.set_dock_icon_mode(previous).await;
            return Err(match rollback {
                Ok(_) => policy_error,
                Err(rollback_error) => format!(
                    "{policy_error}; also failed to restore the saved setting: {rollback_error}"
                ),
            });
        }
        Ok(())
    }

    #[cfg(not(target_os = "macos"))]
    {
        let _ = (app, mode);
        Err("Dock icon visibility is only supported on macOS".into())
    }
}

/// 按需打开主窗口:webview 仅在需要界面时创建,关闭窗口即销毁释放内存。
pub(crate) fn open_main_window(app: &AppHandle) -> tauri::Result<()> {
    open_main_window_at(app, None)
}

/// 打开主窗口并定位到指定前端 Hash 路由（例如 `#/remote`）。
pub(crate) fn open_main_window_route(app: &AppHandle, hash_route: &str) -> tauri::Result<()> {
    open_main_window_at(app, Some(hash_route))
}

fn open_main_window_at(app: &AppHandle, hash_route: Option<&str>) -> tauri::Result<()> {
    let runtime = app.state::<DesktopRuntime>();
    let existing = app.get_webview_window(MAIN_WINDOW_LABEL);
    let reopening = existing.is_some();
    let window = match existing {
        Some(window) => window,
        None => create_main_window(app, hash_route)?,
    };
    #[cfg(target_os = "macos")]
    {
        let mode = runtime.dock_icon_mode();
        if let Err(error) = apply_dock_activation_policy(app, mode, true) {
            tracing::warn!(%error, "failed to update Dock icon when opening main window");
        }
    }
    if reopening {
        window.unminimize()?;
    }
    window.show()?;
    if let (true, Some(route)) = (reopening, hash_route) {
        if let Ok(encoded) = serde_json::to_string(route) {
            let _ = window.eval(format!("window.location.hash = {encoded};"));
        }
    }
    runtime.window_opened.store(true, Ordering::Relaxed);
    window.set_focus()
}

/// Starts the embedded backend in the background and supervises it.
///
/// Start in parallel with WebView construction. BackendTracker retains the
/// outcome even when the window has not yet subscribed to events.
fn spawn_backend(app: &AppHandle) {
    let runtime = app.state::<DesktopRuntime>();
    if !runtime.backend.begin_start() {
        return;
    }
    let mut lifecycle = runtime.lifecycle.lock().expect("lifecycle lock poisoned");
    let Some(supervisor) = lifecycle.supervisor.as_mut() else {
        return;
    };
    let handle = app.clone();
    // Spawn through the raw tokio handle: the supervisor joins these tasks
    // itself, so it needs the tokio handle rather than Tauri's wrapper.
    let task = tauri::async_runtime::handle()
        .inner()
        .spawn(async move { run_backend(handle).await });
    supervisor.supervise("backend", task);
}

async fn run_backend(app: AppHandle) {
    let started = std::time::Instant::now();
    let server = match prepare_backend(&app).await {
        Ok(server) => server,
        Err(message) => {
            tracing::error!(%message, "embedded backend failed to start");
            app.state::<DesktopRuntime>()
                .backend
                .publish_failed(&app, message);
            return;
        }
    };
    tracing::debug!(
        phase = "prepared",
        elapsed_ms = started.elapsed().as_millis() as u64,
        "desktop startup"
    );
    let listener = match server.bind().await {
        Ok(listener) => listener,
        Err(error) => {
            tracing::error!(%error, "embedded backend could not bind its listener");
            app.state::<DesktopRuntime>()
                .backend
                .publish_failed(&app, error.to_string());
            return;
        }
    };
    tracing::debug!(
        phase = "bound",
        elapsed_ms = started.elapsed().as_millis() as u64,
        "desktop startup"
    );
    let address = match listener.local_addr() {
        Ok(address) => address,
        Err(error) => {
            app.state::<DesktopRuntime>()
                .backend
                .publish_failed(&app, error.to_string());
            return;
        }
    };
    // Give this WebView its own short-lived session. The long-lived control
    // token stays in the backend and the on-disk launch record.
    let control_token = server.mint_control_session();
    let store = server.store();

    {
        // Keep claiming the shutdown token and registering its task atomic
        // with respect to ExitRequested taking the supervisor.
        let runtime = app.state::<DesktopRuntime>();
        let mut lifecycle = runtime.lifecycle.lock().expect("lifecycle lock poisoned");
        let Some(supervisor) = lifecycle.supervisor.as_mut() else {
            return;
        };
        let shutdown = supervisor.shutdown_token();
        let serve_app = app.clone();
        let serve = tokio::spawn(async move {
            if let Err(error) = server.serve_on(listener, shutdown.clone()).await {
                if !shutdown.is_cancelled() {
                    tracing::error!(%error, "desktop server stopped unexpectedly");
                    serve_app.exit(1);
                }
            }
        });
        supervisor.supervise("backend-serve", serve);
    }

    tracing::debug!(
        phase = "publishing",
        elapsed_ms = started.elapsed().as_millis() as u64,
        "desktop startup"
    );
    app.state::<DesktopRuntime>().backend.publish_ready(
        &app,
        format!("http://{address}"),
        control_token,
    );

    // The service can answer while AppKit is still creating the window.
    if app
        .state::<DesktopRuntime>()
        .exiting
        .load(Ordering::Acquire)
    {
        return;
    }
    let desktop_settings = {
        // Serialize startup's read and apply with changes made in Settings.
        #[cfg(target_os = "macos")]
        let runtime = app.state::<DesktopRuntime>();
        #[cfg(target_os = "macos")]
        let _update = runtime.dock_policy_updates.lock().await;
        let settings = store.desktop_settings().await.unwrap_or_default();
        #[cfg(target_os = "macos")]
        if let Err(error) = apply_dock_icon_mode(&app, settings.dock_icon_mode).await {
            tracing::warn!(%error, "failed to restore the Dock icon preference");
        }
        settings
    };
    let started_by_autostart = std::env::args_os().any(|arg| arg == AUTOSTART_ARG);

    tracing::debug!(
        phase = "preferences",
        elapsed_ms = started.elapsed().as_millis() as u64,
        "desktop startup"
    );
    // Honour silent autostart, which can only be read once the store exists.
    if started_by_autostart && desktop_settings.silent_start {
        return;
    }
    let callback_app = app.clone();
    if let Err(error) = app.run_on_main_thread(move || {
        let runtime = callback_app.state::<DesktopRuntime>();
        if !runtime.window_opened.load(Ordering::Relaxed)
            && !runtime.exiting.load(Ordering::Acquire)
        {
            if let Err(error) = open_main_window(&callback_app) {
                tracing::warn!(%error, "failed to open the main window after startup");
            }
        }
    }) {
        tracing::warn!(%error, "failed to schedule opening the main window after startup");
    }
}

async fn prepare_backend(app: &AppHandle) -> std::result::Result<App, String> {
    let mut config = Config::desktop().map_err(|error| error.to_string())?;
    // 插件的 minAppVersion 按桌面应用版本判定,而不是内嵌 server 库的版本。
    config.app_version = env!("CARGO_PKG_VERSION").into();
    #[cfg(dev)]
    {
        // `tauri dev` loads the Vite dev server, so its origin must be accepted
        // as well. The packaged build only accepts the WebView origins.
        config.console = Some(crbyok_server::config::ConsoleSource::Proxy(
            "http://localhost:1420"
                .parse()
                .expect("Vite development URL"),
        ));
    }
    let server = App::prepare_desktop(config)
        .await
        .map_err(|error| error.to_string())?
        .merge_router(desktop_api_router(app.clone()));
    let runtime = app.state::<DesktopRuntime>();
    let mut lifecycle = runtime.lifecycle.lock().expect("lifecycle lock poisoned");
    lifecycle.store = Some(server.store());
    lifecycle.plugins = server.desktop_plugins();
    lifecycle.control_auth = Some(server.control_auth_handle());
    Ok(server)
}

#[tauri::command]
async fn retry_backend(app: AppHandle) -> std::result::Result<(), String> {
    spawn_backend(&app);
    Ok(())
}

/// Mints a replacement session token after the current one expires.
///
/// The desktop window calls this through the API transport when the backend
/// answers 401, so a long-running window keeps working without restarting the
/// backend or writing a token to disk.
#[tauri::command]
fn refresh_control_session(
    runtime: tauri::State<'_, DesktopRuntime>,
) -> std::result::Result<String, String> {
    let lifecycle = runtime.lifecycle.lock().expect("lifecycle lock poisoned");
    lifecycle
        .control_auth
        .as_ref()
        .map(crbyok_server::control::ControlAuth::mint_session)
        .ok_or_else(|| "the embedded backend is not ready".to_owned())
}

// Native process I/O is confined to the main WebView. No loopback HTTP bridge.
fn desktop_plugins(
    window: &WebviewWindow,
) -> Result<crbyok_server::plugin::PluginRegistry, String> {
    if window.label() != MAIN_WINDOW_LABEL {
        return Err("disabled".into());
    }
    window
        .state::<DesktopRuntime>()
        .lifecycle
        .lock()
        .expect("lifecycle lock poisoned")
        .plugins
        .clone()
        .ok_or_else(|| "closed".into())
}

#[tauri::command]
async fn antigravity_accounts(
    window: WebviewWindow,
    operation: crbyok_server::plugin::agent::profiles::Operation,
) -> Result<crbyok_server::plugin::agent::profiles::Accounts, String> {
    desktop_plugins(&window)?
        .antigravity_accounts(operation)
        .await
}

#[tauri::command]
async fn agent_status(
    kind: crbyok_server::plugin::agent::Kind,
    window: WebviewWindow,
) -> Result<&'static str, String> {
    desktop_plugins(&window)?.agent_status(kind).await
}

#[tauri::command]
async fn agent_connect(
    kind: crbyok_server::plugin::agent::Kind,
    window: WebviewWindow,
    id: String,
    events: tauri::ipc::Channel<serde_json::Value>,
) -> Result<(), String> {
    desktop_plugins(&window)?
        .connect_agent(kind, id, move |event| events.send(event).is_ok())
        .await
}

#[tauri::command]
fn agent_action(
    kind: crbyok_server::plugin::agent::Kind,
    window: WebviewWindow,
    id: String,
    action: crbyok_server::plugin::agent::Action,
) -> Result<(), String> {
    desktop_plugins(&window)?.agent_command(kind, &id, action)
}

pub fn run() -> ExitCode {
    let diagnostics = match StartupDiagnostics::initialize() {
        Ok(diagnostics) => diagnostics,
        Err(error) => {
            startup::report_logging_failure(error.as_ref());
            return ExitCode::FAILURE;
        }
    };
    #[cfg(unix)]
    {
        let open_file_limit = match crate::resource_limits::raise_open_file_limit() {
            Ok(limit) => limit,
            Err(error) => {
                diagnostics.report_fatal(&error);
                return ExitCode::FAILURE;
            }
        };
        tracing::info!(
            requested = crate::resource_limits::REQUESTED_OPEN_FILE_LIMIT,
            previous = open_file_limit.previous,
            effective = open_file_limit.effective,
            hard = open_file_limit.hard,
            "open file limit configured"
        );
    }
    tracing::info!(
        version = env!("CARGO_PKG_VERSION"),
        os = std::env::consts::OS,
        architecture = std::env::consts::ARCH,
        log_directory = %diagnostics.log_directory().display(),
        "desktop starting"
    );

    let started_by_autostart = std::env::args_os().any(|arg| arg == AUTOSTART_ARG);

    let app = tauri::Builder::default()
        .invoke_handler(tauri::generate_handler![
            set_dock_icon_mode,
            crate::backend::backend_status,
            retry_backend,
            refresh_control_session,
            antigravity_accounts,
            agent_status,
            agent_connect,
            agent_action,
            crate::update::check_portable_update,
            crate::update::install_portable_update,
        ])
        .plugin(tauri_plugin_single_instance::init(|app, args, _| {
            if !args.iter().any(|arg| arg == AUTOSTART_ARG) {
                let callback_app = app.clone();
                if let Err(error) = app.run_on_main_thread(move || {
                    if let Err(error) = open_main_window(&callback_app) {
                        tracing::warn!(%error, "failed to open the main window for a second instance");
                    }
                }) {
                    tracing::warn!(%error, "failed to schedule opening the main window for a second instance");
                }
            }
        }))
        .plugin(tauri_plugin_clipboard_manager::init())
        .plugin(tauri_plugin_opener::init())
        .plugin(tauri_plugin_process::init())
        .plugin(tauri_plugin_updater::Builder::new().build())
        .setup(move |app| {
            app.handle().plugin(tauri_plugin_autostart::init(
                tauri_plugin_autostart::MacosLauncher::LaunchAgent,
                Some(vec![AUTOSTART_ARG]),
            ))?;
            app.add_capability(main_window_capability())?;
            app.manage(DesktopRuntime {
                backend: BackendTracker::new(),
                lifecycle: Mutex::new(Lifecycle {
                    supervisor: Some(Supervisor::new()),
                    store: None,
                    plugins: None,
                    control_auth: None,
                }),
                exiting: AtomicBool::new(false),
                window_opened: AtomicBool::new(false),
                #[cfg(target_os = "macos")]
                dock_icon_mode: Mutex::new(DockIconMode::default()),
                #[cfg(target_os = "macos")]
                // Keep Tauri's normal foreground launch. A hide/show round trip
                // during startup can leave a Regular app without a Dock tile.
                applied_dock_policy: Mutex::new(DockActivationPolicy::Regular),
                #[cfg(target_os = "macos")]
                dock_policy_updates: tokio::sync::Mutex::new(()),
            });
            // Only the isolated benchmark bundle accepts a graceful quit on stdin.
            if app.config().identifier == "dev.crbyok.startupbench" {
                let handle = app.handle().clone();
                std::thread::spawn(move || {
                    let mut command = String::new();
                    if std::io::stdin().read_line(&mut command).is_ok() && command.trim() == "quit" {
                        handle.exit(0);
                    }
                });
            }
            spawn_backend(app.handle());
            if !started_by_autostart {
                let started = std::time::Instant::now();
                if let Err(error) = open_main_window(app.handle()) {
                    let runtime = app.state::<DesktopRuntime>();
                    let mut lifecycle = runtime.lifecycle.lock().expect("lifecycle lock poisoned");
                    if let Some(supervisor) = lifecycle.supervisor.take() {
                        supervisor.shutdown_token().cancel();
                    }
                    return Err(error.into());
                }
                tracing::debug!(elapsed_ms = started.elapsed().as_millis() as u64, "main window created");
            }
            tray::create(app)?;
            crate::update::signal_ready_if_requested()?;
            Ok(())
        })
        .build(app_context());
    let app = match app {
        Ok(app) => app,
        Err(error) => {
            diagnostics.report_fatal(&error);
            return ExitCode::FAILURE;
        }
    };

    app.run(|app, event| match event {
        // code 为 None 表示所有窗口已被关闭(轻量模式),阻止退出,
        // 转发服务继续在托盘后台运行;code 为 Some 时是显式退出请求。
        RunEvent::ExitRequested { code, api, .. } => match code {
            None => api.prevent_exit(),
            Some(_) => {
                let runtime = app.state::<DesktopRuntime>();
                if !runtime.exiting.swap(true, Ordering::AcqRel) {
                    api.prevent_exit();
                    let supervisor = runtime
                        .lifecycle
                        .lock()
                        .expect("lifecycle lock poisoned")
                        .supervisor
                        .take();
                    let app = app.clone();
                    tauri::async_runtime::spawn(async move {
                        if let Some(supervisor) = supervisor {
                            let problems = supervisor.shutdown(SHUTDOWN_GRACE).await;
                            if !problems.is_empty() {
                                tracing::warn!(?problems, "tasks did not stop cleanly");
                            }
                        }
                        app.exit(0);
                    });
                }
            }
        },
        #[cfg(target_os = "macos")]
        RunEvent::WindowEvent {
            label,
            event: tauri::WindowEvent::Destroyed,
            ..
        } if label == MAIN_WINDOW_LABEL => {
            let runtime = app.state::<DesktopRuntime>();
            if !runtime.exiting.load(Ordering::Acquire) {
                let mode = runtime.dock_icon_mode();
                if dock_activation_policy(mode, false) == DockActivationPolicy::Accessory {
                    if let Err(error) = apply_dock_activation_policy(app, mode, false) {
                        tracing::warn!(%error, "failed to hide Dock icon after closing main window");
                    }
                }
            }
        }
        #[cfg(target_os = "macos")]
        RunEvent::Reopen {
            has_visible_windows: false,
            ..
        } => {
            if let Err(error) = open_main_window(app) {
                tracing::warn!(%error, "failed to open the main window for a macOS Reopen event");
            }
        }
        _ => {}
    });

    ExitCode::SUCCESS
}

#[cfg(test)]
mod tests {
    use crbyok_server::storage::DockIconMode;

    use super::{dock_activation_policy, DockActivationPolicy, MAIN_WINDOW_PERMISSIONS};

    #[test]
    fn agent_commands_are_only_available_to_the_local_main_window() {
        use super::{main_window_capability, MAIN_WINDOW_LABEL};
        use tauri::ipc::Origin;

        let mut context = super::app_context();
        let acl = context.runtime_authority_mut();
        acl.add_capability(main_window_capability()).unwrap();
        let remote = Origin::Remote {
            url: "http://127.0.0.1:8080/".parse().unwrap(),
        };
        for command in [
            "antigravity_accounts",
            "agent_status",
            "agent_connect",
            "agent_action",
        ] {
            let allowed = |label: &str, origin: &Origin| {
                acl.resolve_access(command, label, label, origin).is_some()
            };
            assert!(allowed(MAIN_WINDOW_LABEL, &Origin::Local), "{command}");
            assert!(!allowed("other", &Origin::Local), "{command}");
            assert!(!allowed(MAIN_WINDOW_LABEL, &remote), "{command}");
        }
    }

    #[test]
    fn main_window_capability_grants_no_shell_execution() {
        assert!(!MAIN_WINDOW_PERMISSIONS
            .iter()
            .any(|permission| permission.contains("terminal")
                || permission.contains("shell")
                || permission.contains("execute")));
    }

    #[test]
    fn dock_mode_maps_to_stable_activation_policies() {
        assert_eq!(
            dock_activation_policy(DockIconMode::Always, true),
            DockActivationPolicy::Regular
        );
        assert_eq!(
            dock_activation_policy(DockIconMode::Always, false),
            DockActivationPolicy::Regular
        );
        assert_eq!(
            dock_activation_policy(DockIconMode::HideWhenClosed, true),
            DockActivationPolicy::Regular
        );
        assert_eq!(
            dock_activation_policy(DockIconMode::HideWhenClosed, false),
            DockActivationPolicy::Accessory
        );
        assert_eq!(
            dock_activation_policy(DockIconMode::Never, true),
            DockActivationPolicy::Accessory
        );
        assert_eq!(
            dock_activation_policy(DockIconMode::Never, false),
            DockActivationPolicy::Accessory
        );
    }
}
