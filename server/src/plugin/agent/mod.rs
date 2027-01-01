//! Isolated desktop and Cursor agent sessions. Neither protocol is a model provider.
mod cli;
mod codex;
pub(crate) mod cursor;
mod delegate;
pub use delegate::Delegate;
pub mod profiles;
mod protocol;
mod record;
pub(crate) use record::Trace;
type Input = (Action, Option<Trace>);

use serde::Deserialize;
use serde_json::{json, Value};
use std::{
    process::Stdio,
    sync::{Arc, Mutex},
    time::Duration,
};
use tokio::{io::BufReader, process::Command, sync::mpsc, task::AbortHandle, time::timeout};

#[derive(Deserialize)]
#[serde(tag = "type", rename_all = "camelCase", deny_unknown_fields)]
pub enum Action {
    Login,
    Logout,
    Model {
        model: String,
    },
    Prompt {
        text: String,
        model: Option<String>,
        effort: Option<String>,
    },
    Disconnect,
}

struct Active {
    id: String,
    commands: mpsc::Sender<Input>,
    task: AbortHandle,
}

impl Drop for Active {
    fn drop(&mut self) {
        self.task.abort();
    }
}

#[derive(Default)]
pub(super) struct Session {
    panel: Mutex<Option<Active>>,
    login: Mutex<tokio_util::sync::CancellationToken>,
    cursor: Arc<Mutex<Arc<cursor::CursorSessions>>>,
    delegates: Mutex<tokio_util::sync::CancellationToken>,
}

enum Conversation<'a> {
    Panel(mpsc::Receiver<Input>),
    Cursor(mpsc::Receiver<Input>),
    Catalog,
    Login,
    Status,
    Task(&'a str, Option<Box<Trace>>),
}

impl Session {
    pub(super) fn cursor(&self) -> Arc<cursor::CursorSessions> {
        self.cursor.lock().unwrap().clone()
    }

    pub(super) fn cancel_cursor(&self) {
        std::mem::take(&mut *self.cursor.lock().unwrap()).revoke();
    }

    pub(super) fn start(
        &self,
        backend: Backend,
        id: String,
        emit: impl Fn(Value) -> bool + Send + Sync + 'static,
    ) {
        let (commands, rx) = mpsc::channel(1);
        let cursor = self.cursor.clone();
        let task = tokio::spawn(async move {
            let emit = |event: Value| {
                if matches!(event["type"].as_str(), Some("auth" | "signedOut")) {
                    std::mem::take(&mut *cursor.lock().unwrap()).revoke();
                }
                emit(event)
            };
            if let Err(code) = run(backend, Conversation::Panel(rx), &emit).await {
                emit(json!({"type":"error","code":code}));
            }
        });
        *self.panel.lock().unwrap() = Some(Active {
            id,
            commands,
            task: task.abort_handle(),
        });
    }

    pub(super) fn send(
        &self,
        id: &str,
        action: Action,
        store: &crate::storage::Store,
    ) -> Result<(), String> {
        let mut guard = self.panel.lock().unwrap();
        let session = guard.as_ref().filter(|s| s.id == id).ok_or("closed")?;
        if matches!(action, Action::Disconnect) {
            *guard = None;
            return Ok(());
        }
        if matches!(action, Action::Logout) {
            self.cancel_delegates();
            self.cancel_cursor();
        }
        let trace =
            matches!(action, Action::Prompt { .. }).then(|| Trace::new(store, "panel", id, None));
        session
            .commands
            .try_send((action, trace))
            .map_err(|_| "closed".into())
    }

    pub(super) fn stop(&self) {
        self.login.lock().unwrap().cancel();
        self.panel.lock().unwrap().take();
        self.cancel_cursor();
        self.cancel_delegates();
    }
}

/// Check the pinned CLI in an isolated directory. Never request a download,
/// browser login, model completion or changes to an existing chat.
pub(super) async fn status(backend: Backend) -> Result<&'static str, String> {
    let kind = backend.kind();
    if kind == Kind::Codex {
        let root = crate::config::managed_data_dir()
            .map_err(|_| "storage")?
            .join("plugins/runtime/codex");
        return match cli::ensure(kind, &root, || Err("missing")).await {
            Ok(_) => Ok("authorized"),
            Err("missing") => Ok("missing"),
            Err(code) => Err(code.into()),
        };
    }
    match timeout(
        Duration::from_secs(15),
        run(backend, Conversation::Status, &|_| false),
    )
    .await
    {
        Ok(Ok(())) => Ok("authorized"),
        Ok(Err("missing")) => Ok("missing"),
        Ok(Err("auth")) => Ok("signedOut"),
        Ok(Err(code)) => Err(code.into()),
        Err(_) => Err("timeout".into()),
    }
}

#[derive(Copy, Clone, Deserialize, PartialEq, Eq, Debug)]
#[serde(rename_all = "lowercase")]
pub enum Kind {
    Antigravity,
    Codex,
}

impl Kind {
    pub(crate) const ALL: [Self; 2] = [Self::Antigravity, Self::Codex];
    pub(crate) fn from_id(id: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|k| k.id() == id)
    }
    pub(crate) fn selection(model: &str) -> Option<(Self, &str)> {
        Self::ALL
            .into_iter()
            .find_map(|k| model.strip_prefix(k.prefix()).map(|id| (k, id)))
    }
    pub(crate) fn id(self) -> &'static str {
        match self {
            Self::Antigravity => super::builtin::ANTIGRAVITY_ACP_ID,
            Self::Codex => super::builtin::CODEX_PLAN_ID,
        }
    }
    pub(crate) fn directory(self) -> &'static str {
        match self {
            Self::Antigravity => "antigravity-acp",
            Self::Codex => "codex-plan",
        }
    }
    pub(crate) fn prefix(self) -> &'static str {
        match self {
            Self::Antigravity => "acp:antigravity:",
            Self::Codex => "app-server:codex:",
        }
    }
    pub(crate) fn name(self) -> &'static str {
        match self {
            Self::Antigravity => "Antigravity",
            Self::Codex => "Codex",
        }
    }
    pub(crate) fn command(self) -> &'static str {
        match self {
            Self::Antigravity => "antigravity",
            Self::Codex => "codex",
        }
    }
}

#[derive(Clone)]
pub(super) enum Backend {
    Antigravity(Option<std::path::PathBuf>),
    Codex(super::PluginRegistry, String),
}
impl Backend {
    fn kind(&self) -> Kind {
        match self {
            Self::Antigravity(_) => Kind::Antigravity,
            Self::Codex(..) => Kind::Codex,
        }
    }
}

async fn run(
    backend: Backend,
    conversation: Conversation<'_>,
    emit: &(impl Fn(Value) -> bool + Sync),
) -> Result<(), &'static str> {
    let kind = backend.kind();
    let root = crate::config::managed_data_dir()
        .map_err(|_| "storage")?
        .join("plugins/runtime")
        .join(kind.command());
    let binary = cli::ensure(kind, &root, || {
        if matches!(conversation, Conversation::Status) {
            return Err("missing");
        }
        if !matches!(conversation, Conversation::Panel(_) | Conversation::Login) {
            return Err("auth");
        }
        emit(json!({"type":"download"}));
        Ok(())
    })
    .await?;
    let work = tempfile::tempdir_in(&root).map_err(|_| "storage")?;
    let cwd = work.path().canonicalize().map_err(|_| "storage")?;
    let mut command = Command::new(binary);
    super::detach_console(&mut command);
    command.current_dir(&cwd).env_clear();
    if let Backend::Antigravity(profile) = &backend {
        let home = profile.clone().unwrap_or_else(|| root.join("home"));
        tokio::fs::create_dir_all(&home)
            .await
            .map_err(|_| "storage")?;
        command
            .arg("acp")
            .args([
                "--disable-telemetry",
                "--sandbox",
                "--include-default-customizations=false",
                "--gemini-dir",
            ])
            .arg(&home)
            .env("AGY_CLI_DISABLE_AUTO_UPDATE", "true");
    }
    // Forward OS and browser essentials only, never host API keys or control tokens.
    for key in [
        "PATH",
        "HOME",
        "USER",
        "LANG",
        "TMP",
        "TEMP",
        "TMPDIR",
        "USERPROFILE",
        "APPDATA",
        "LOCALAPPDATA",
        "SYSTEMROOT",
        "COMSPEC",
        "PATHEXT",
        "XDG_RUNTIME_DIR",
        "DBUS_SESSION_BUS_ADDRESS",
        "DISPLAY",
        "WAYLAND_DISPLAY",
        "HTTPS_PROXY",
        "HTTP_PROXY",
        "NO_PROXY",
    ] {
        if let Some(value) = std::env::var_os(key) {
            command.env(key, value);
        }
    }
    let expiry = match backend {
        Backend::Antigravity(profile) => {
            if let Some(dir) = profile {
                command
                    .env("GEMINI_HOME", &dir)
                    .env("HOME", &dir)
                    .env("USERPROFILE", &dir)
                    .env("AGY_CLI_FORCE_FILE_TOKEN_STORAGE", "1")
                    .env("AGY_ACP_FORCE_FILE_STORAGE", "1")
                    .env("AGY_ENABLE_SHARED_SERVER", "false");
            }
            None
        }
        Backend::Codex(registry, account) => {
            let (token, expires) = registry.codex_token(&account).await?;
            codex::configure(&mut command, &cwd, &token);
            Some(expires)
        }
    };
    let mut child = command
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .kill_on_drop(true)
        .spawn()
        .map_err(|_| "launch")?;
    let input = child.stdin.take().ok_or("launch")?;
    let output = BufReader::new(child.stdout.take().ok_or("launch")?);
    let result = tokio::select! {
        result = async {
        if let Some(expires)=expiry {
            codex::serve(input,output,&cwd,conversation,emit,expires).await
        }else{
            protocol::serve(input, output, &cwd, conversation, emit).await
        }
    } => result,
        _ = child.wait() => Err("closed"),
    };
    let _ = timeout(Duration::from_secs(3), child.kill()).await;
    result
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    #[ignore = "downloads the pinned official CLI, requires a fresh isolated home and CRBYOK_DATA_DIR"]
    async fn official_cli_requests_sign_in_without_opening_browser() {
        let (tx, rx) = mpsc::channel(1);
        let result = run(
            Backend::Antigravity(None),
            Conversation::Panel(rx),
            &|event| match event["type"].as_str() {
                Some("download") => true,
                Some("auth") => false,
                _ => panic!("unexpected agent event"),
            },
        )
        .await;
        drop(tx);
        assert_eq!(result, Ok(()));
    }
}
