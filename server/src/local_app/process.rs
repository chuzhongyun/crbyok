//! Detects, gracefully quits, and relaunches the local Cursor / Grok Build app.

#[cfg(not(windows))]
use std::time::Duration;

#[cfg(not(windows))]
use tokio::process::Command;

#[cfg(not(windows))]
use crate::{Error, Result};

pub(super) mod env;
#[cfg(any(windows, test))]
pub(super) mod windows;
#[cfg(windows)]
use windows::is_platform_cursor_running;

pub async fn is_cursor_running() -> bool {
    is_platform_cursor_running().await
}

pub(in crate::local_app) async fn running_cursor_pids() -> Option<Vec<u32>> {
    if cfg!(test) {
        return None;
    }
    running_platform_cursor_pids().await
}

#[cfg(not(windows))]
pub(in crate::local_app) async fn restart_cursor_with_env(
    proxy_env: Option<env::Environment>,
) -> Result<()> {
    let target = close_platform_cursor().await?;
    launch_platform_cursor(&target, proxy_env).await
}

#[cfg(not(windows))]
pub(in crate::local_app) async fn close_cursor() -> Result<String> {
    close_platform_cursor().await
}

#[cfg(not(windows))]
pub(in crate::local_app) async fn launch_cursor(
    target: &str,
    proxy_env: Option<env::Environment>,
) -> Result<()> {
    launch_platform_cursor(target, proxy_env).await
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
async fn running_platform_cursor_pids() -> Option<Vec<u32>> {
    unix_process_pids(&MACOS_APP_NAMES).await
}

#[cfg(target_os = "macos")]
fn macos_app_binary(app_name: &str) -> Option<std::path::PathBuf> {
    let mut roots = vec![std::path::PathBuf::from("/Applications")];
    if let Some(home) = dirs::home_dir() {
        roots.push(home.join("Applications"));
    }
    roots
        .into_iter()
        .map(|root| {
            root.join(format!("{app_name}.app"))
                .join("Contents/MacOS")
                .join(app_name)
        })
        .find(|path| path.is_file())
}

#[cfg(target_os = "macos")]
async fn close_platform_cursor() -> Result<String> {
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

    Ok(app_name.to_owned())
}

#[cfg(target_os = "macos")]
async fn launch_platform_cursor(app_name: &str, proxy_env: Option<env::Environment>) -> Result<()> {
    if let Some(vars) = proxy_env {
        // Launch the app binary directly so Electron and Molten's launchd
        // agent-host-daemon inherit the scoped HTTP_PROXY/HTTPS_PROXY/CA env
        // without touching Cursor.app or global shell rc files.
        let binary = macos_app_binary(app_name).ok_or_else(|| {
            Error::Config(format!(
                "未找到 {app_name}.app 可执行文件，请检查 /Applications 安装路径"
            ))
        })?;
        Command::new(&binary)
            .envs(vars)
            .stdin(std::process::Stdio::null())
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .spawn()
            .map_err(|error| Error::Config(format!("无法通过代理启动 {app_name}: {error}")))?;
        return Ok(());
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
async fn running_platform_cursor_pids() -> Option<Vec<u32>> {
    unix_process_pids(&LINUX_PROCESS_NAMES).await
}

#[cfg(target_os = "linux")]
fn linux_launch_target_for_pids(pids: &[u32]) -> Option<String> {
    for pid in pids {
        let proc_dir = std::path::PathBuf::from(format!("/proc/{pid}"));
        if let Ok(raw_env) = std::fs::read(proc_dir.join("environ")) {
            for entry in raw_env.split(|byte| *byte == 0) {
                if let Some(value) = entry.strip_prefix(b"APPIMAGE=") {
                    if let Ok(path) = std::str::from_utf8(value) {
                        let trimmed = path.trim();
                        if !trimmed.is_empty() && std::path::Path::new(trimmed).is_file() {
                            return Some(trimmed.to_owned());
                        }
                    }
                }
            }
        }
        if let Ok(exe) = std::fs::read_link(proc_dir.join("exe")) {
            if let Some(path) = exe.to_str() {
                if !path.starts_with("/tmp/.mount_") && exe.is_file() {
                    return Some(path.to_owned());
                }
            }
        }
    }
    None
}

#[cfg(target_os = "linux")]
async fn close_platform_cursor() -> Result<String> {
    let mut launch_bin = "cursor".to_owned();
    let mut had_running = false;
    if let Some(pids) = unix_process_pids(&LINUX_PROCESS_NAMES).await {
        if let Some(detected) = linux_launch_target_for_pids(&pids) {
            launch_bin = detected;
        }
    }
    for name in LINUX_PROCESS_NAMES {
        if is_unix_process_running(name).await {
            had_running = true;
            if name == "grok-build" && launch_bin == "cursor" {
                launch_bin = "grok-build".to_owned();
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
    Ok(launch_bin)
}

#[cfg(target_os = "linux")]
async fn launch_platform_cursor(
    launch_bin: &str,
    proxy_env: Option<env::Environment>,
) -> Result<()> {
    let mut command = Command::new(launch_bin);
    if let Some(vars) = proxy_env {
        command.envs(vars);
    }
    command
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

#[cfg(any(target_os = "macos", target_os = "linux"))]
async fn unix_process_pids(names: &[&str]) -> Option<Vec<u32>> {
    let mut pids = Vec::new();
    for name in names {
        let output = Command::new("pgrep")
            .args(["-x", name])
            .output()
            .await
            .ok()?;
        if output.status.success() {
            for line in String::from_utf8_lossy(&output.stdout).lines() {
                if let Ok(pid) = line.trim().parse::<u32>() {
                    if !pids.contains(&pid) {
                        pids.push(pid);
                    }
                }
            }
        } else if output.status.code() != Some(1) {
            return None;
        }
    }
    Some(pids)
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

#[cfg(windows)]
async fn running_platform_cursor_pids() -> Option<Vec<u32>> {
    windows::running_session_pids().await
}

#[cfg(not(any(target_os = "macos", target_os = "linux", target_os = "windows")))]
async fn is_platform_cursor_running() -> bool {
    false
}

#[cfg(not(any(target_os = "macos", target_os = "linux", target_os = "windows")))]
async fn running_platform_cursor_pids() -> Option<Vec<u32>> {
    None
}

#[cfg(not(any(target_os = "macos", target_os = "linux", target_os = "windows")))]
async fn close_platform_cursor() -> Result<String> {
    Err(Error::Config(format!(
        "restarting Cursor is unsupported on {}",
        std::env::consts::OS
    )))
}

#[cfg(not(any(target_os = "macos", target_os = "linux", target_os = "windows")))]
async fn launch_platform_cursor(_target: &str, _proxy_env: Option<env::Environment>) -> Result<()> {
    Err(Error::Config(format!(
        "restarting Cursor is unsupported on {}",
        std::env::consts::OS
    )))
}
