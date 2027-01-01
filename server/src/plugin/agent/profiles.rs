//! Named Antigravity sign-ins. Only the CLI reads and writes its login data.
//! None selects the original machine sign-in. New logins never touch that store.
use super::{run, Backend, Conversation, Kind, Session};
use crate::plugin::{state::PluginStateStore, PluginRegistry};
use serde::{Deserialize, Serialize};
use std::{path::PathBuf, time::Duration};
use tokio_util::sync::CancellationToken;
use uuid::Uuid;

const KEY: &str = "google-profiles";
type Result<T> = std::result::Result<T, &'static str>;

#[derive(Serialize, Deserialize)]
pub struct Profile {
    id: Uuid,
    label: String,
}

#[derive(Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Accounts {
    selected: Option<Uuid>,
    machine_label: Option<String>,
    profiles: Vec<Profile>,
}

#[derive(Deserialize)]
#[serde(tag = "type", rename_all = "camelCase", deny_unknown_fields)]
pub enum Operation {
    List,
    Add { label: String },
    Cancel,
    Select { id: Option<Uuid> },
    Rename { id: Option<Uuid>, label: String },
    Remove { id: Uuid },
}

fn root() -> Result<PathBuf> {
    Ok(crate::config::managed_data_dir()
        .map_err(|_| "storage")?
        .join("plugins/data")
        .join(Kind::Antigravity.id())
        .join("profiles"))
}

impl Accounts {
    pub(in crate::plugin) async fn load(state: &PluginStateStore) -> Result<Self> {
        let data = state
            .data
            .read(Kind::Antigravity.id(), KEY)
            .await
            .map_err(|_| "storage")?;
        if data.is_null() {
            return Ok(Self::default());
        }
        serde_json::from_value(data).map_err(|_| "storage")
    }
    async fn save(&self, state: &PluginStateStore) -> Result<()> {
        state
            .data
            .update(
                Kind::Antigravity.id(),
                KEY,
                &serde_json::to_value(self).map_err(|_| "storage")?,
            )
            .await
            .map_err(|_| "storage")
    }

    pub(in crate::plugin) fn backend(&self) -> Result<Backend> {
        let Some(id) = self.selected else {
            return Ok(Backend::Antigravity(None));
        };
        if !self.profiles.iter().any(|p| p.id == id) {
            return Err("profile");
        }
        let path = root()?.join(id.to_string());
        if !path.is_dir() || path.is_symlink() {
            return Err("profile");
        }
        Ok(Backend::Antigravity(Some(path)))
    }

    fn label(&self, label: &str, except: Option<Option<Uuid>>) -> Result<String> {
        let label = label.trim();
        if label.is_empty() || label.chars().count() > 64 || label.chars().any(char::is_control) {
            return Err("label");
        }
        if (except != Some(None) && self.machine_label.as_deref() == Some(label))
            || self
                .profiles
                .iter()
                .any(|p| Some(Some(p.id)) != except && p.label == label)
        {
            return Err("duplicate");
        }
        Ok(label.to_owned())
    }
}

impl Session {
    fn replace_login(&self) -> CancellationToken {
        let mut login = self.login.lock().unwrap();
        std::mem::take(&mut *login).cancel();
        login.clone()
    }
}

async fn sign_in() -> Result<tempfile::TempDir> {
    let root = root()?;
    tokio::fs::create_dir_all(&root)
        .await
        .map_err(|_| "storage")?;
    let mut builder = tempfile::Builder::new();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        builder.permissions(std::fs::Permissions::from_mode(0o700));
    }
    let dir = builder
        .prefix("sign-in-")
        .tempdir_in(root)
        .map_err(|_| "storage")?;
    let backend = Backend::Antigravity(Some(dir.path().to_owned()));
    run(backend.clone(), Conversation::Login, &|_| true).await?;
    // A fresh process must be able to use the login before we publish it.
    run(backend, Conversation::Status, &|_| false).await?;
    Ok(dir)
}

pub(in crate::plugin) async fn manage(
    registry: &PluginRegistry,
    session: &Session,
    op: Operation,
) -> Result<Accounts> {
    let plugin = Kind::Antigravity.id();
    let guard = registry.lock_plugin_op(plugin).await;
    let state = registry.state();
    if !state
        .plugin_settings(plugin)
        .await
        .map_err(|_| "storage")?
        .enabled
        || !registry.antigravity_installed()
    {
        return Err("disabled");
    }
    let mut accounts = Accounts::load(state).await?;
    match op {
        Operation::List => {}
        Operation::Cancel => {
            session.replace_login();
        }
        Operation::Add { label } => {
            let label = accounts.label(&label, None)?;
            let token = session.replace_login();
            drop(guard);
            let dir = tokio::select! {
                biased;
                _=token.cancelled()=>return Err("cancelled"),
                r=tokio::time::timeout(Duration::from_secs(600),sign_in())=>r.map_err(|_|"timeout")??,
            };
            let _guard = registry.lock_plugin_op(plugin).await;
            if token.is_cancelled() {
                return Err("cancelled");
            }
            accounts = Accounts::load(state).await?;
            let id = Uuid::new_v4();
            let label = accounts.label(&label, None)?;
            let path = root()?.join(id.to_string());
            tokio::fs::rename(dir.path(), &path)
                .await
                .map_err(|_| "storage")?;
            accounts.profiles.push(Profile { id, label });
            if let Err(e) = accounts.save(state).await {
                let _ = tokio::fs::remove_dir_all(path).await;
                return Err(e);
            }
        }
        Operation::Select { id } => {
            if id != accounts.selected {
                accounts.selected = id;
                accounts.backend()?;
                accounts.save(state).await?;
                session.stop();
            }
        }
        Operation::Rename { id, label } => {
            let label = accounts.label(&label, Some(id))?;
            if let Some(id) = id {
                accounts
                    .profiles
                    .iter_mut()
                    .find(|p| p.id == id)
                    .ok_or("profile")?
                    .label = label;
            } else {
                accounts.machine_label = Some(label);
            }
            accounts.save(state).await?;
        }
        Operation::Remove { id } => {
            if accounts.selected == Some(id) {
                return Err("active");
            }
            let index = accounts
                .profiles
                .iter()
                .position(|p| p.id == id)
                .ok_or("profile")?;
            let path = root()?.join(id.to_string());
            if path.exists() {
                tokio::fs::remove_dir_all(path)
                    .await
                    .map_err(|_| "storage")?;
            }
            accounts.profiles.remove(index);
            accounts.save(state).await?;
        }
    }
    Ok(accounts)
}
