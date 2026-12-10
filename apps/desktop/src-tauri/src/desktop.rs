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
    "clipboard-manager:allow-write-text",
    "autostart:default",
    "process:allow-restart",
    "updater:default",
];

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

fn desktop_api_router(app: AppHandle) -> Router {
    Router::new()
        .route(
            "/__byok-api__/api/v2/desktop/open-external-url",
            post(open_external_url_handler),
        )
        .layer(Extension(app))
}

fn create_main_window(app: &AppHandle) -> tauri::Result<WebviewWindow> {
    // The window paints the packaged assets right away. The backend binds its
    // listener in a background task and is reached over
    // `http://127.0.0.1:<port>` once ready.
    let builder =
        WebviewWindowBuilder::new(app, MAIN_WINDOW_LABEL, WebviewUrl::App("index.html".into()))
            .title("CR BYOK")
            .inner_size(820.0, 558.0)
            .min_inner_size(820.0, 558.0)
            .center()
            .background_color(Color(20, 20, 20, 255))
            .decorations(cfg!(target_os = "macos"))
            .shadow(true)
            .resizable(true)
            .visible(false);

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
    let policy = match dock_activation_policy(mode, has_open_window) {
        DockActivationPolicy::Regular => ActivationPolicy::Regular,
        DockActivationPolicy::Accessory => ActivationPolicy::Accessory,
    };
    app.set_activation_policy(policy)
}

#[cfg(target_os = "macos")]
async fn apply_dock_activation_policy_confirmed(
    app: &AppHandle,
    mode: DockIconMode,
    has_open_window: bool,
) -> std::result::Result<(), String> {
    let (sender, receiver) = tokio::sync::oneshot::channel();
    let callback_app = app.clone();
    app.run_on_main_thread(move || {
        let _ = sender.send(apply_dock_activation_policy(
            &callback_app,
            mode,
            has_open_window,
        ));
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
        runtime.set_cached_dock_icon_mode(mode);

        let has_open_window = app.get_webview_window(MAIN_WINDOW_LABEL).is_some();
        if let Err(policy_error) =
            apply_dock_activation_policy_confirmed(&app, mode, has_open_window).await
        {
            runtime.set_cached_dock_icon_mode(previous);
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
    let runtime = app.state::<DesktopRuntime>();
    #[cfg(target_os = "macos")]
    {
        let mode = runtime.dock_icon_mode();
        if dock_activation_policy(mode, true) == DockActivationPolicy::Regular {
            if let Err(error) = apply_dock_activation_policy(app, mode, true) {
                tracing::warn!(%error, "failed to show Dock icon when opening main window");
            }
        }
    }
    if let Some(window) = app.get_webview_window(MAIN_WINDOW_LABEL) {
        window.unminimize()?;
        window.show()?;
        window.set_focus()?;
        runtime.window_opened.store(true, Ordering::Relaxed);
        return Ok(());
    }
    let window = create_main_window(app)?;
    window.show()?;
    window.set_focus()?;
    runtime.window_opened.store(true, Ordering::Relaxed);
    Ok(())
}

/// Starts the embedded backend in the background and supervises it.
///
/// The window is already on screen when this runs, so failures are reported
/// through [`BackendTracker`] instead of aborting the first paint.
fn spawn_backend(app: &AppHandle) {
    let runtime = app.state::<DesktopRuntime>();
    if !runtime.backend.begin_start() {
        return;
    }
    let handle = app.clone();
    // Spawn through the raw tokio handle: the supervisor joins these tasks
    // itself, so it needs the tokio handle rather than Tauri's wrapper.
    let task = tauri::async_runtime::handle()
        .inner()
        .spawn(async move { run_backend(handle).await });
    let mut lifecycle = runtime.lifecycle.lock().expect("lifecycle lock poisoned");
    if let Some(supervisor) = lifecycle.supervisor.as_mut() {
        supervisor.supervise("backend", task);
    }
}

async fn run_backend(app: AppHandle) {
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

    let desktop_settings = store.desktop_settings().await.unwrap_or_default();
    let started_by_autostart = std::env::args_os().any(|arg| arg == AUTOSTART_ARG);
    let already_opened = app
        .state::<DesktopRuntime>()
        .window_opened
        .load(Ordering::Relaxed);
    let should_open_window =
        !already_opened && !(started_by_autostart && desktop_settings.silent_start);

    #[cfg(target_os = "macos")]
    {
        let dock_icon_mode = desktop_settings.dock_icon_mode;
        app.state::<DesktopRuntime>()
            .set_cached_dock_icon_mode(dock_icon_mode);
        let has_open_window =
            app.get_webview_window(MAIN_WINDOW_LABEL).is_some() || should_open_window;
        if let Err(error) =
            apply_dock_activation_policy_confirmed(&app, dock_icon_mode, has_open_window).await
        {
            tracing::warn!(%error, "failed to restore the Dock icon preference");
        }
    }

    let shutdown = {
        let lifecycle = app.state::<DesktopRuntime>();
        let lifecycle = lifecycle.lifecycle.lock().expect("lifecycle lock poisoned");
        lifecycle
            .supervisor
            .as_ref()
            .map(Supervisor::shutdown_token)
    };
    let Some(shutdown) = shutdown else {
        tracing::warn!("backend started while the application is shutting down");
        return;
    };

    let serve_app = app.clone();
    let serve = tokio::spawn(async move {
        if let Err(error) = server.serve_on(listener, shutdown.clone()).await {
            if !shutdown.is_cancelled() {
                tracing::error!(%error, "desktop server stopped unexpectedly");
                serve_app.exit(1);
            }
        }
    });
    {
        let runtime = app.state::<DesktopRuntime>();
        let mut lifecycle = runtime.lifecycle.lock().expect("lifecycle lock poisoned");
        if let Some(supervisor) = lifecycle.supervisor.as_mut() {
            supervisor.supervise("backend-serve", serve);
        }
    }

    app.state::<DesktopRuntime>().backend.publish_ready(
        &app,
        format!("http://{address}"),
        control_token,
    );

    // Honour silent autostart, which can only be read once the store exists.
    if app
        .state::<DesktopRuntime>()
        .window_opened
        .load(Ordering::Relaxed)
    {
        return;
    }
    if started_by_autostart && desktop_settings.silent_start {
        tracing::info!("silent autostart enabled; starting without the main window");
        return;
    }
    if let Err(error) = open_main_window(&app) {
        tracing::warn!(%error, "failed to open the main window after startup");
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
    let server = App::new(config)
        .await
        .map_err(|error| error.to_string())?
        .merge_router(desktop_api_router(app.clone()));
    app.state::<DesktopRuntime>()
        .lifecycle
        .lock()
        .expect("lifecycle lock poisoned")
        .store = Some(server.store());
    app.state::<DesktopRuntime>()
        .lifecycle
        .lock()
        .expect("lifecycle lock poisoned")
        .control_auth = Some(server.control_auth_handle());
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
            crate::update::check_portable_update,
            crate::update::install_portable_update,
        ])
        .plugin(tauri_plugin_single_instance::init(|app, args, _| {
            if !args.iter().any(|arg| arg == AUTOSTART_ARG) {
                if let Err(error) = open_main_window(app) {
                    tracing::warn!(%error, "failed to open the main window for a second instance");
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
                    control_auth: None,
                }),
                exiting: AtomicBool::new(false),
                window_opened: AtomicBool::new(false),
                #[cfg(target_os = "macos")]
                dock_icon_mode: Mutex::new(DockIconMode::default()),
                #[cfg(target_os = "macos")]
                dock_policy_updates: tokio::sync::Mutex::new(()),
            });
            if !started_by_autostart {
                open_main_window(app.handle())?;
            }
            spawn_backend(app.handle());
            tray::create(app)?;
            crate::update::signal_ready_if_requested()?;
            Ok(())
        })
        .build(tauri::generate_context!());
    let mut app = match app {
        Ok(app) => app,
        Err(error) => {
            diagnostics.report_fatal(&error);
            return ExitCode::FAILURE;
        }
    };

    // Start as an accessory before the event loop becomes ready. The backend
    // restores the persisted policy once the store is open, avoiding a
    // transient Dock icon while the window paints.
    #[cfg(target_os = "macos")]
    app.set_activation_policy(ActivationPolicy::Accessory);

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
