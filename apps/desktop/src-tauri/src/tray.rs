use tauri::{
    menu::{Menu, MenuItem, PredefinedMenuItem},
    tray::TrayIconBuilder,
    App,
};

#[cfg(target_os = "windows")]
use tauri::tray::{MouseButton, MouseButtonState, TrayIconEvent};

use crate::desktop::{open_main_window, open_main_window_route};

const OPEN_MENU_ID: &str = "tray-open";
const REMOTE_MENU_ID: &str = "tray-remote";
const QUIT_MENU_ID: &str = "tray-quit";

pub fn create(app: &mut App) -> tauri::Result<()> {
    let open = MenuItem::with_id(app, OPEN_MENU_ID, "打开 CR BYOK", true, None::<&str>)?;
    let remote = MenuItem::with_id(app, REMOTE_MENU_ID, "手机远控", true, None::<&str>)?;
    let separator = PredefinedMenuItem::separator(app)?;
    let quit = MenuItem::with_id(app, QUIT_MENU_ID, "退出", true, None::<&str>)?;
    let menu = Menu::with_items(app, &[&open, &remote, &separator, &quit])?;

    TrayIconBuilder::with_id("main")
        .icon(tauri::include_image!("./icons/32x32.png"))
        .tooltip("CR BYOK")
        .menu(&menu)
        .show_menu_on_left_click(cfg!(target_os = "macos"))
        .on_menu_event(|app, event| match event.id().as_ref() {
            OPEN_MENU_ID => {
                if let Err(error) = open_main_window(app) {
                    tracing::warn!(%error, "failed to open the main window from the tray menu");
                }
            }
            REMOTE_MENU_ID => {
                if let Err(error) = open_main_window_route(app, "#/remote") {
                    tracing::warn!(%error, "failed to open remote control page from the tray menu");
                }
            }
            QUIT_MENU_ID => app.exit(0),
            _ => {}
        })
        .on_tray_icon_event(|tray, event| {
            #[cfg(target_os = "windows")]
            if let TrayIconEvent::Click {
                button: MouseButton::Left,
                button_state: MouseButtonState::Up,
                ..
            } = event
            {
                if let Err(error) = open_main_window(tray.app_handle()) {
                    tracing::warn!(%error, "failed to open the main window from the tray icon");
                }
            }

            #[cfg(not(target_os = "windows"))]
            let _ = (tray, event);
        })
        .build(app)?;
    Ok(())
}
