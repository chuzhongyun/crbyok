//! Detects, gracefully quits, and relaunches the local Cursor / Grok Build app.

use std::time::Duration;

use tokio::process::Command;

use crate::{Error, Result};

#[cfg(windows)]
const CREATE_NO_WINDOW: u32 = 0x0800_0000;

#[cfg(windows)]
fn hide_console(command: &mut Command) {
    command.creation_flags(CREATE_NO_WINDOW);
}

pub async fn is_cursor_running() -> bool {
    is_platform_cursor_running().await
}

pub async fn restart_cursor() -> Result<()> {
    restart_platform_cursor().await
}

#[cfg(target_os = "macos")]
const MACOS_APP_NAMES: [&str; 2] = ["Grok Build", "Cursor"];

#[cfg(target_os = "macos")]
async fn is_platform_cursor_running() -> bool {
    for name in MACOS_APP_NAMES {
        if is_unix_process_running(name).await {
            return true;
        }
    }
    false
}

#[cfg(target_os = "macos")]
async fn restart_platform_cursor() -> Result<()> {
    let mut target_app: Option<&'static str> = None;
    for name in MACOS_APP_NAMES {
        if is_unix_process_running(name).await {
            target_app = Some(name);
            break;
        }
    }
    let app_name = target_app.unwrap_or_else(|| {
        if std::path::Path::new("/Applications/Grok Build.app").exists() {
            "Grok Build"
        } else {
            "Cursor"
        }
    });

    if is_macos_app_tree_running(app_name).await {
        // 1. 先尝试 AppleScript 优雅退出（加超时 + kill_on_drop，防止无 Automation 权限或卡死时阻塞，
        //    也避免超时的 osascript 残留到新进程启动后再发一次 quit）。
        let script = format!("tell application \"{app_name}\" to quit");
        let mut apple_cmd = Command::new("osascript");
        apple_cmd.args(["-e", &script]).kill_on_drop(true);
        let apple_quit_ok = tokio::time::timeout(Duration::from_secs(3), apple_cmd.status())
            .await
            .ok()
            .and_then(|res| res.ok())
            .is_some_and(|status| status.success());

        // 若 AppleScript 成功送达，给 Electron 充足时间保存工作区与关闭扩展宿主；
        // 若未获 Automation 权限导致失败，直接进入 SIGTERM，不再白等。
        let exited = if apple_quit_ok {
            wait_for_macos_app_exit(app_name, Duration::from_secs(6)).await
        } else {
            !is_macos_app_tree_running(app_name).await
        };

        // 2. 仍未退出则发 SIGTERM 给主进程。
        if !exited {
            let _ = terminate_unix_process(app_name, false).await;
            if !wait_for_macos_app_exit(app_name, Duration::from_secs(4)).await {
                // 3. 仍卡住则 SIGKILL 清理主进程与残余 Helper 子进程，避免新旧实例争抢 SingletonLock。
                let _ = terminate_unix_process(app_name, true).await;
                let _ = terminate_macos_helpers(app_name, true).await;
                if !wait_for_macos_app_exit(app_name, Duration::from_secs(3)).await {
                    return Err(Error::Config(format!(
                        "{app_name} 未能在超时内完全退出，请先手动退出后再重新打开"
                    )));
                }
            }
        }

        // 4. 留出短暂缓冲让 macOS LaunchServices 与 Electron SingletonLock 彻底释放，
        //    避免立刻 `open -a` 撞上刚注销中的实例导致无响应。
        tokio::time::sleep(Duration::from_millis(500)).await;
    }

    let launched = Command::new("open").args(["-a", app_name]).status().await?;
    if launched.success() {
        Ok(())
    } else {
        Err(Error::Config(format!("failed to relaunch {app_name}")))
    }
}

#[cfg(target_os = "macos")]
fn macos_app_tree_pattern(app_name: &str) -> String {
    format!("/{app_name}\\.app/Contents/(MacOS|Frameworks)/")
}

#[cfg(target_os = "macos")]
async fn is_macos_app_tree_running(app_name: &str) -> bool {
    if is_unix_process_running(app_name).await {
        return true;
    }
    let pattern = macos_app_tree_pattern(app_name);
    Command::new("pgrep")
        .args(["-f", &pattern])
        .status()
        .await
        .is_ok_and(|status| status.success())
}

#[cfg(target_os = "macos")]
async fn wait_for_macos_app_exit(app_name: &str, timeout: Duration) -> bool {
    let deadline = tokio::time::Instant::now() + timeout;
    while tokio::time::Instant::now() < deadline {
        if !is_macos_app_tree_running(app_name).await {
            return true;
        }
        tokio::time::sleep(Duration::from_millis(200)).await;
    }
    !is_macos_app_tree_running(app_name).await
}

#[cfg(target_os = "macos")]
async fn terminate_macos_helpers(app_name: &str, force: bool) -> Result<()> {
    let pattern = macos_app_tree_pattern(app_name);
    let mut cmd = Command::new("pkill");
    if force {
        cmd.arg("-9");
    }
    let status = cmd.args(["-f", &pattern]).status().await?;
    if status.success() || status.code() == Some(1) {
        Ok(())
    } else {
        Err(Error::Config(format!(
            "failed to terminate {app_name} helper processes"
        )))
    }
}

#[cfg(target_os = "linux")]
const LINUX_PROCESS_NAMES: [&str; 3] = ["grok-build", "cursor", "Cursor"];

#[cfg(target_os = "linux")]
async fn is_platform_cursor_running() -> bool {
    for name in LINUX_PROCESS_NAMES {
        if is_unix_process_running(name).await {
            return true;
        }
    }
    false
}

#[cfg(target_os = "linux")]
async fn restart_platform_cursor() -> Result<()> {
    let mut launch_bin = "cursor";
    let mut had_running = false;
    for name in LINUX_PROCESS_NAMES {
        if is_unix_process_running(name).await {
            had_running = true;
            if name == "grok-build" {
                launch_bin = "grok-build";
            }
            let _ = terminate_unix_process(name, false).await;
            if !wait_for_unix_exit(name, Duration::from_secs(5)).await {
                let _ = terminate_unix_process(name, true).await;
                if !wait_for_unix_exit(name, Duration::from_secs(3)).await {
                    return Err(Error::Config(format!(
                        "{name} did not exit cleanly before relaunch"
                    )));
                }
            }
        }
    }
    if had_running {
        tokio::time::sleep(Duration::from_millis(500)).await;
    }
    Command::new(launch_bin)
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .spawn()
        .map(|_| ())
        .map_err(|error| Error::Config(format!("failed to relaunch {launch_bin}: {error}")))
}

#[cfg(any(target_os = "macos", target_os = "linux"))]
async fn is_unix_process_running(name: &str) -> bool {
    Command::new("pgrep")
        .args(["-x", name])
        .status()
        .await
        .is_ok_and(|status| status.success())
}

#[cfg(target_os = "linux")]
async fn wait_for_unix_exit(name: &str, timeout: Duration) -> bool {
    let deadline = tokio::time::Instant::now() + timeout;
    while tokio::time::Instant::now() < deadline {
        if !is_unix_process_running(name).await {
            return true;
        }
        tokio::time::sleep(Duration::from_millis(200)).await;
    }
    !is_unix_process_running(name).await
}

#[cfg(any(target_os = "macos", target_os = "linux"))]
async fn terminate_unix_process(name: &str, force: bool) -> Result<()> {
    let mut cmd = Command::new("pkill");
    if force {
        cmd.arg("-9");
    }
    let terminated = cmd.args(["-x", name]).status().await?;
    if terminated.success() || terminated.code() == Some(1) {
        Ok(())
    } else {
        Err(Error::Config(format!(
            "failed to terminate the {name} process"
        )))
    }
}

#[cfg(target_os = "windows")]
async fn is_platform_cursor_running() -> bool {
    for image in ["Grok Build.exe", "Cursor.exe"] {
        if is_windows_image_running(image).await {
            return true;
        }
    }
    false
}

#[cfg(target_os = "windows")]
async fn is_windows_image_running(image: &str) -> bool {
    let mut list = Command::new("tasklist");
    hide_console(&mut list);
    let Ok(output) = list
        .args(["/FI", &format!("IMAGENAME eq {image}"), "/NH", "/FO", "CSV"])
        .output()
        .await
    else {
        return false;
    };
    output.status.success()
        && String::from_utf8_lossy(&output.stdout)
            .to_ascii_lowercase()
            .contains(&image.to_ascii_lowercase())
}

#[cfg(target_os = "windows")]
async fn restart_platform_cursor() -> Result<()> {
    let (image, process_name, fallback_rel) = if is_windows_image_running("Grok Build.exe").await {
        (
            "Grok Build.exe",
            "Grok Build",
            "Programs\\grok-build\\Grok Build.exe",
        )
    } else {
        ("Cursor.exe", "Cursor", "Programs\\cursor\\Cursor.exe")
    };

    let mut path_cmd = Command::new("powershell");
    hide_console(&mut path_cmd);
    let detected_path = path_cmd
        .args([
            "-NoProfile",
            "-Command",
            &format!(
                "(Get-Process -Name '{}' -ErrorAction SilentlyContinue | Select-Object -First 1 -ExpandProperty Path)",
                process_name
            ),
        ])
        .output()
        .await
        .ok()
        .filter(|output| output.status.success())
        .map(|output| String::from_utf8_lossy(&output.stdout).trim().to_owned())
        .filter(|value| !value.is_empty());

    if is_windows_image_running(image).await {
        let mut kill = Command::new("taskkill");
        hide_console(&mut kill);
        let _ = kill.args(["/F", "/T", "/IM", image]).status().await;
        tokio::time::sleep(Duration::from_millis(600)).await;
    }

    let executable = detected_path.or_else(|| {
        std::env::var("LOCALAPPDATA")
            .ok()
            .map(|dir| format!("{dir}\\{fallback_rel}"))
            .filter(|candidate| std::path::Path::new(candidate).exists())
    });
    let Some(executable) = executable else {
        return Err(Error::Config(format!(
            "could not locate {image} executable to relaunch"
        )));
    };
    let mut spawn = Command::new(&executable);
    hide_console(&mut spawn);
    spawn
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .spawn()
        .map(|_| ())
        .map_err(|error| Error::Config(format!("failed to relaunch {executable}: {error}")))
}

#[cfg(not(any(target_os = "macos", target_os = "linux", target_os = "windows")))]
async fn is_platform_cursor_running() -> bool {
    false
}

#[cfg(not(any(target_os = "macos", target_os = "linux", target_os = "windows")))]
async fn restart_platform_cursor() -> Result<()> {
    Err(Error::Config(format!(
        "restarting Cursor is unsupported on {}",
        std::env::consts::OS
    )))
}
