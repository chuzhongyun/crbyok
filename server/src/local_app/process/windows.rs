//! Windows restarts never edit the parent environment, system proxy or shortcuts.
use crate::{Error, Result};
use std::{
    path::{Path, PathBuf},
    process::Stdio,
    time::Duration,
};
use tokio::process::Command;

#[cfg(test)]
use super::env::proxy_environment;
pub(in crate::local_app) use super::env::{
    clear_proxy_launch, environment, mark_proxy_launch, Environment,
};

#[cfg(windows)]
fn powershell(script: &'static str) -> Command {
    let mut command = Command::new("powershell.exe");
    #[cfg(windows)]
    command.creation_flags(0x0800_0000);
    // Default hosts run inside Cursor. Beta can run an independent Node
    // process that survives the last window. Never select arbitrary node.exe.
    const AGENTS: &str = r#"
function Get-CursorAgents {
    Get-CimInstance Win32_Process -Filter "SessionId=$session AND (Name='node.exe' OR Name='Cursor.exe' OR Name='Grok Build.exe')" -Property ProcessId,CommandLine |
        Where-Object {
            $_.CommandLine -match '[\\/]cursor-agent-host[\\/]dist[\\/]agent-host-daemon[\\/]dist[\\/]bin[\\/]daemon\.cjs(?=["\s]|$)' -or
            $_.CommandLine -match '(?:^|\s)--process-title(?:=|\s+)"?grok-agents"?(?=\s|$)'
        } |
        Select-Object -ExpandProperty ProcessId
}
"#;
    command
        .args(["-NoProfile", "-NonInteractive", "-Command"])
        .arg(format!("{AGENTS}\n{script}"))
        .kill_on_drop(true);
    command
}

#[cfg(windows)]
pub(super) async fn is_platform_cursor_running() -> bool {
    running_in_session().await.unwrap_or(false)
}

#[cfg(windows)]
pub(in crate::local_app) async fn running_in_session() -> Option<bool> {
    const RUNNING: &str = r#"
$session = (Get-Process -Id $PID).SessionId
$apps = @(Get-Process -Name 'Cursor','Grok Build' -ErrorAction SilentlyContinue | Where-Object { $_.SessionId -eq $session })
if ($apps.Count) { exit 0 }
exit 2
"#;
    match tokio::time::timeout(Duration::from_secs(4), powershell(RUNNING).output())
        .await
        .ok()?
        .ok()?
        .status
        .code()?
    {
        0 => Some(true),
        2 => Some(false),
        _ => None,
    }
}

#[cfg(windows)]
pub(in crate::local_app) async fn running_session_pids() -> Option<Vec<u32>> {
    const PIDS: &str = r#"
$session = (Get-Process -Id $PID).SessionId
@(Get-Process -Name 'Cursor','Grok Build' -ErrorAction SilentlyContinue | Where-Object { $_.SessionId -eq $session } | Select-Object -ExpandProperty Id) -join "`n"
"#;
    let output = tokio::time::timeout(Duration::from_secs(4), powershell(PIDS).output())
        .await
        .ok()?
        .ok()?;
    if !output.status.success() {
        return None;
    }
    Some(
        String::from_utf8_lossy(&output.stdout)
            .lines()
            .filter_map(|line| line.trim().parse::<u32>().ok())
            .collect(),
    )
}

/// Passive snapshot only. No process IDs, addresses or paths leave PowerShell.
#[cfg(windows)]
pub(crate) async fn proxy_sample(port: u16) -> &'static str {
    const OBSERVE: &str = r#"
$ErrorActionPreference = 'Stop'
$session = (Get-Process -Id $PID).SessionId
$apps = @(Get-Process -Name 'Cursor','Grok Build' -ErrorAction SilentlyContinue | Where-Object { $_.SessionId -eq $session })
$owners = @(Get-CursorAgents)
if (!$owners.Count -and !$apps.Count) { exit 10 }
$connections = @(Get-NetTCPConnection -ErrorAction Stop | Where-Object { $_.State -eq 'Established' -and $_.RemoteAddress -eq '127.0.0.1' -and $_.RemotePort -eq [uint16]$env:CRBYOK_SAMPLE_PORT } | Select-Object -ExpandProperty OwningProcess)
if ($owners.Count) {
    if (@($owners | Where-Object { $connections -contains $_ }).Count) { exit 11 }
    exit 12
}
if (@($apps | Where-Object { $connections -contains $_.Id }).Count) { exit 13 }
exit 14
"#;
    let mut sample = powershell(OBSERVE);
    sample.env("CRBYOK_SAMPLE_PORT", port.to_string());
    match tokio::time::timeout(Duration::from_secs(4), sample.output())
        .await
        .ok()
        .and_then(|result| result.ok())
        .and_then(|output| output.status.code())
    {
        Some(10) => "cursor_not_running",
        Some(11) => "agent_connected",
        Some(12) => "agent_no_connection_observed",
        Some(13) => "cursor_connected",
        Some(14) => "cursor_no_connection_observed",
        _ => "unknown",
    }
}

// Pass only static code. Never interpolate an executable path into PowerShell.
// The daemon can also be named Cursor.exe. Wait for all helpers in this session.
#[cfg(windows)]
const CLOSE_CURSOR: &str = r#"
$ErrorActionPreference = 'Stop'
[Console]::OutputEncoding = [Text.UTF8Encoding]::new($false)
$session = (Get-Process -Id $PID).SessionId
$apps = @(Get-CimInstance Win32_Process -Filter "SessionId=$session AND (Name='Cursor.exe' OR Name='Grok Build.exe')" -Property ProcessId,ParentProcessId,ExecutablePath)
$agents = @(Get-CursorAgents)
if (!$apps.Count) {
    if ($agents.Count) { exit 3 }
    exit 0
}
$roots = @($apps | Where-Object { $_.ParentProcessId -notin $apps.ProcessId -and $_.ProcessId -notin $agents })
if ($roots.Count -ne 1 -or !$roots[0].ExecutablePath) { exit 2 }
$path = $roots[0].ExecutablePath
if (@($apps | Where-Object { $_.ExecutablePath -and $_.ExecutablePath -ne $path }).Count) { exit 2 }
$main = Get-Process -Id $roots[0].ProcessId
if ($main.Path -ne $path -or !$main.CloseMainWindow()) { exit 2 }
$timer = [Diagnostics.Stopwatch]::StartNew()
do {
    if ($timer.Elapsed.TotalSeconds -ge 10) { exit 3 }
    Start-Sleep -Milliseconds 200
    $remaining = @(Get-Process -Name 'Cursor','Grok Build' -ErrorAction SilentlyContinue | Where-Object { $_.SessionId -eq $session })
    if (!$remaining.Count) { $remaining = @(Get-CursorAgents) }
} while ($remaining.Count)
[Console]::WriteLine($path)
exit 0
"#;

fn exit_timeout() -> Error {
    Error::Config("等待 Cursor 和 Agent Host 退出超时。请保存工作并完整退出后再试。".into())
}

fn executable(code: Option<i32>, stdout: &[u8]) -> Result<PathBuf> {
    match code {
        Some(0) => (),
        Some(2) => {
            return Err(Error::Config(
                "存在多个实例或无法确认主窗口，请手动退出 Cursor 和 Grok Build 后再试。".into(),
            ))
        }
        Some(3) => return Err(exit_timeout()),
        _ => {
            return Err(Error::Config(
                "无法检查 Cursor 进程，请检查 Windows PowerShell 和 CIM 服务。".into(),
            ))
        }
    }
    let path = std::str::from_utf8(stdout)
        .map_err(|_| Error::Config("无法读取 Cursor 安装路径".into()))?
        .trim();
    if !path.is_empty() {
        return Ok(PathBuf::from(path));
    }
    [
        ("LOCALAPPDATA", "Programs/Cursor/Cursor.exe"),
        ("ProgramFiles", "Cursor/Cursor.exe"),
        ("LOCALAPPDATA", "Programs/grok-build/Grok Build.exe"),
        ("ProgramFiles", "Grok Build/Grok Build.exe"),
    ]
    .into_iter()
    .filter_map(|(key, rel)| std::env::var_os(key).map(|base| PathBuf::from(base).join(rel)))
    .find(|p| p.is_file())
    .ok_or_else(|| Error::Config("未找到 Cursor，请先手动打开目标应用后再试。".into()))
}

#[cfg(windows)]
pub(in crate::local_app) async fn close_cursor() -> Result<PathBuf> {
    let mut command = powershell(CLOSE_CURSOR);
    let output = tokio::time::timeout(Duration::from_secs(15), command.output())
        .await
        .map_err(|_| exit_timeout())??;
    let path = executable(output.status.code(), &output.stdout)?;
    super::super::compatibility::remember_executable(&path);
    Ok(path)
}

fn launch_command(path: &Path, env: Environment) -> Command {
    let mut command = Command::new(path);
    command
        .envs(env)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    command
}

pub(in crate::local_app) async fn launch(path: &Path, env: Environment) -> Result<()> {
    let mut child = launch_command(path, env)
        .spawn()
        .map_err(|_| Error::Config("无法启动 Cursor，请检查安装和权限。".into()))?;
    // Electron exits quickly when it only handed off to an existing instance.
    if tokio::time::timeout(Duration::from_millis(800), child.wait())
        .await
        .is_ok()
    {
        return Err(Error::Config(
            "Cursor 新进程已退出，请确认旧实例已完整退出后再试。".into(),
        ));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    const URL: &str = "http://127.0.0.1:55455";
    const CA: &str = r"C:\用户\本地 证书\ca.pem";

    #[test]
    fn only_proxy_launch_adds_variables_and_loopback_exclusions() {
        let inherited = [
            ("no_Proxy".into(), "internal,LOCALHOST,internal,::1".into()),
            ("http_proxy".into(), URL.into()),
        ];
        let before = std::env::var_os("HTTPS_PROXY");
        let env = proxy_environment(URL, Path::new(CA), inherited).unwrap();
        let command = launch_command(Path::new("Cursor.exe"), env);
        let vars: std::collections::HashMap<_, _> = command
            .as_std()
            .get_envs()
            // Windows folds environment keys case-insensitively.
            .map(|(k, v)| {
                (
                    k.to_str().unwrap().to_ascii_uppercase(),
                    v.unwrap().to_str().unwrap(),
                )
            })
            .collect();
        assert_eq!(vars["NO_PROXY"], "internal,LOCALHOST,::1,127.0.0.1");
        assert_eq!(vars["HTTP_PROXY"], URL);
        assert_eq!(vars["HTTPS_PROXY"], URL);
        assert_eq!(vars["NODE_USE_ENV_PROXY"], "1");
        assert_eq!(vars["NODE_EXTRA_CA_CERTS"], CA);
        assert_eq!(vars.len(), 5);
        assert_eq!(std::env::var_os("HTTPS_PROXY"), before);
        assert_eq!(
            launch_command(Path::new("Cursor.exe"), vec![])
                .as_std()
                .get_envs()
                .count(),
            0
        );
        let other = proxy_environment("http://127.0.0.1:52341", Path::new(CA), []).unwrap();
        assert_eq!(other[0].1, "http://127.0.0.1:52341");
    }

    #[test]
    fn policy_conflicts_are_rejected_without_exposing_values() {
        for (key, value) in [
            ("hTtP_PrOXy", "private"),
            ("HTTPS_PROXY", "private"),
            ("ALL_PROXY", "private"),
            ("node_extra_ca_certs", "private"),
            ("NODE_USE_ENV_PROXY", "0"),
            ("no_proxy", "internal,*"),
            ("NO_PROXY", "*.cursor.sh"),
            ("NO_PROXY", "api2.cursor.sh:443"),
            ("NO_PROXY", "https://API2.cursor.sh.:443/"),
            ("NO_PROXY", "internal;api2.cursor.sh"),
        ] {
            let error = proxy_environment(URL, Path::new(CA), [(key.into(), value.into())])
                .unwrap_err()
                .to_string();
            assert!(error.contains(&key.to_ascii_uppercase()));
            assert!(!error.contains("private"));
        }
    }

    #[test]
    fn ambiguous_or_timed_out_instances_never_return_a_launch_target() {
        let path = r"C:\用户\Grok Build\Grok Build.exe";
        for code in [None, Some(1), Some(2), Some(3)] {
            assert!(executable(code, path.as_bytes()).is_err());
        }
        assert_eq!(
            executable(Some(0), path.as_bytes()).unwrap(),
            Path::new(path)
        );
    }

    #[tokio::test]
    async fn recovery_marker_is_empty_and_can_be_reused_and_cleared() {
        let dir = tempfile::tempdir().unwrap();
        let marker = dir.path().join("proxy-launch");
        mark_proxy_launch(&marker).await.unwrap();
        mark_proxy_launch(&marker).await.unwrap();
        assert_eq!(tokio::fs::metadata(&marker).await.unwrap().len(), 0);
        clear_proxy_launch(&marker).await;
        assert!(!marker.exists());
        assert!(mark_proxy_launch(dir.path()).await.is_err());
    }

    #[tokio::test]
    async fn missing_certificate_and_executable_stop_launch() {
        let tmp = tempfile::tempdir().unwrap();
        assert!(environment(URL, &tmp.path().join("absent.pem"))
            .await
            .is_err());
        assert!(launch(&tmp.path().join("absent.exe"), vec![])
            .await
            .is_err());
    }
}
