//! Integrates local Cursor account state.
use std::{
    collections::BTreeMap,
    fs::{self, OpenOptions},
    io::Write,
    path::{Path, PathBuf},
};

#[cfg(unix)]
use std::os::unix::fs::OpenOptionsExt;

use base64::{
    engine::general_purpose::{STANDARD, URL_SAFE_NO_PAD},
    Engine,
};
use serde::{Deserialize, Serialize};
use serde_json::json;
use sqlx::{Connection, Row, SqliteConnection};

use crate::{Error, Result};

const EMAIL: &str = "cursor@ai.com";
const SIGN_UP_TYPE: &str = "Google";
const SUBJECT: &str = "cursor-local-user";
const MEMBERSHIP_TYPE: &str = "ultra";
const SUBSCRIPTION_STATUS: &str = "active";
const ACCOUNT_BACKUP_VERSION: u32 = 1;
const STATSIG_BOOTSTRAP_KEY: &str = "workbench.experiments.statsigBootstrap";
const LEGACY_ACCESS_TOKEN_KEY: &str = "cursor.accessToken";

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum CursorAccountMode {
    Real,
    Virtual,
    #[default]
    SignedOut,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SwitchCursorAccountTarget {
    Real,
    Virtual,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct CursorAccountInfo {
    pub mode: CursorAccountMode,
    pub email: Option<String>,
    pub has_real_backup: bool,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
struct AccountBackupFile {
    version: u32,
    backed_up_at_ms: i64,
    entries: BTreeMap<String, String>,
}

pub async fn inspect_account(backup_path: &Path) -> CursorAccountInfo {
    let Ok(db_path) = state_db_path() else {
        return CursorAccountInfo {
            mode: CursorAccountMode::SignedOut,
            email: None,
            has_real_backup: backup_path.is_file(),
        };
    };
    match inspect_account_at(&db_path, backup_path).await {
        Ok(info) => info,
        Err(error) => {
            tracing::warn!(%error, "failed to inspect Cursor account state");
            CursorAccountInfo {
                mode: CursorAccountMode::SignedOut,
                email: None,
                has_real_backup: backup_path.is_file(),
            }
        }
    }
}

pub async fn switch_to_virtual(backup_path: &Path) -> Result<CursorAccountInfo> {
    switch_to_virtual_at(&state_db_path()?, backup_path).await
}

pub async fn switch_to_real(backup_path: &Path) -> Result<CursorAccountInfo> {
    switch_to_real_at(&state_db_path()?, backup_path).await
}

pub async fn inject_if_missing() -> Result<()> {
    inject_if_missing_at(&state_db_path()?).await
}

fn state_db_path() -> Result<PathBuf> {
    let home = dirs::home_dir()
        .ok_or_else(|| Error::Config("cannot resolve user home directory".into()))?;
    match std::env::consts::OS {
        "macos" => {
            Ok(home.join("Library/Application Support/Cursor/User/globalStorage/state.vscdb"))
        }
        "windows" => Ok(std::env::var_os("APPDATA")
            .map(PathBuf::from)
            .unwrap_or_else(|| home.join("AppData/Roaming"))
            .join("Cursor/User/globalStorage/state.vscdb")),
        "linux" => Ok(std::env::var_os("XDG_CONFIG_HOME")
            .map(PathBuf::from)
            .filter(|path| path.is_absolute())
            .unwrap_or_else(|| home.join(".config"))
            .join("Cursor/User/globalStorage/state.vscdb")),
        platform => Err(Error::Config(format!(
            "Cursor account injection is unsupported on {platform}"
        ))),
    }
}

async fn inject_if_missing_at(path: &Path) -> Result<()> {
    if let Some(parent) = path.parent() {
        tokio::fs::create_dir_all(parent).await?;
    }
    let options = sqlx::sqlite::SqliteConnectOptions::new()
        .filename(path)
        .create_if_missing(true);
    let mut connection = SqliteConnection::connect_with(&options).await?;
    sqlx::query(
        "CREATE TABLE IF NOT EXISTS ItemTable (key TEXT UNIQUE ON CONFLICT REPLACE, value BLOB)",
    )
    .execute(&mut connection)
    .await?;

    let token = local_token()?;
    let account = sqlx::query("SELECT CAST(value AS TEXT) AS value FROM ItemTable WHERE key = ?")
        .bind("cursorAuth/accessToken")
        .fetch_optional(&mut connection)
        .await?;
    if account.is_some_and(|row| {
        row.try_get::<String, _>("value")
            .is_ok_and(|value| !value.trim().is_empty() && value != token)
    }) {
        return Ok(());
    }

    let values = [
        ("cursorAuth/accessToken", token.as_str()),
        ("cursorAuth/refreshToken", token.as_str()),
        ("cursorAuth/cachedEmail", EMAIL),
        ("cursorAuth/cachedSignUpType", SIGN_UP_TYPE),
        ("cursorAuth/stripeMembershipAuthId", SUBJECT),
        ("cursorAuth/stripeMembershipType", MEMBERSHIP_TYPE),
        ("cursorAuth/stripeSubscriptionStatus", SUBSCRIPTION_STATUS),
    ];
    let mut transaction = connection.begin().await?;
    for (key, value) in values {
        sqlx::query("INSERT OR REPLACE INTO ItemTable(key, value) VALUES(?, ?)")
            .bind(key)
            .bind(value)
            .execute(&mut *transaction)
            .await?;
    }
    transaction.commit().await?;
    tracing::info!(
        email = EMAIL,
        subject = SUBJECT,
        "injected local Cursor account"
    );
    Ok(())
}

async fn inspect_account_at(path: &Path, backup_path: &Path) -> Result<CursorAccountInfo> {
    let has_real_backup = backup_path.is_file();
    if !path.is_file() {
        return Ok(CursorAccountInfo {
            mode: CursorAccountMode::SignedOut,
            email: None,
            has_real_backup,
        });
    }
    let options = sqlx::sqlite::SqliteConnectOptions::new()
        .filename(path)
        .read_only(true);
    let mut connection = SqliteConnection::connect_with(&options).await?;
    let table_exists: Option<String> = sqlx::query_scalar(
        "SELECT name FROM sqlite_master WHERE type = 'table' AND name = 'ItemTable'",
    )
    .fetch_optional(&mut connection)
    .await?;
    if table_exists.is_none() {
        return Ok(CursorAccountInfo {
            mode: CursorAccountMode::SignedOut,
            email: None,
            has_real_backup,
        });
    }
    let access_token: Option<String> =
        sqlx::query_scalar("SELECT CAST(value AS TEXT) FROM ItemTable WHERE key = ?")
            .bind("cursorAuth/accessToken")
            .fetch_optional(&mut connection)
            .await?;
    let cached_email: Option<String> =
        sqlx::query_scalar("SELECT CAST(value AS TEXT) FROM ItemTable WHERE key = ?")
            .bind("cursorAuth/cachedEmail")
            .fetch_optional(&mut connection)
            .await?
            .map(|value: String| value.trim().to_owned())
            .filter(|value| !value.is_empty());

    let local = local_token()?;
    let trimmed_token = access_token
        .as_deref()
        .map(str::trim)
        .filter(|value| !value.is_empty());
    let (mode, email) = match trimmed_token {
        None => (CursorAccountMode::SignedOut, None),
        Some(token) if token == local => (
            CursorAccountMode::Virtual,
            Some(cached_email.unwrap_or_else(|| EMAIL.to_owned())),
        ),
        Some(_) => (CursorAccountMode::Real, cached_email),
    };
    Ok(CursorAccountInfo {
        mode,
        email,
        has_real_backup,
    })
}

async fn switch_to_virtual_at(path: &Path, backup_path: &Path) -> Result<CursorAccountInfo> {
    if let Some(parent) = path.parent() {
        tokio::fs::create_dir_all(parent).await?;
    }
    let options = sqlx::sqlite::SqliteConnectOptions::new()
        .filename(path)
        .create_if_missing(true);
    let mut connection = SqliteConnection::connect_with(&options).await?;
    sqlx::query(
        "CREATE TABLE IF NOT EXISTS ItemTable (key TEXT UNIQUE ON CONFLICT REPLACE, value BLOB)",
    )
    .execute(&mut connection)
    .await?;

    let token = local_token()?;
    let current_token: Option<String> =
        sqlx::query_scalar("SELECT CAST(value AS TEXT) FROM ItemTable WHERE key = ?")
            .bind("cursorAuth/accessToken")
            .fetch_optional(&mut connection)
            .await?;
    let has_real_account = current_token
        .as_deref()
        .map(str::trim)
        .is_some_and(|value| !value.is_empty() && value != token);

    if has_real_account {
        let rows = sqlx::query(
            "SELECT key, CAST(value AS BLOB) AS value FROM ItemTable \
             WHERE key LIKE 'cursorAuth/%' OR key = ? OR key = ? ORDER BY key",
        )
        .bind(LEGACY_ACCESS_TOKEN_KEY)
        .bind(STATSIG_BOOTSTRAP_KEY)
        .fetch_all(&mut connection)
        .await?;
        let mut entries = BTreeMap::new();
        for row in rows {
            let key: String = row.try_get("key")?;
            let raw: Vec<u8> = row.try_get("value")?;
            entries.insert(key, STANDARD.encode(raw));
        }
        let backup = AccountBackupFile {
            version: ACCOUNT_BACKUP_VERSION,
            backed_up_at_ms: chrono::Utc::now().timestamp_millis(),
            entries,
        };
        write_backup_file_atomic(backup_path, &backup)?;
    }

    let values = [
        ("cursorAuth/accessToken", token.as_str()),
        ("cursorAuth/refreshToken", token.as_str()),
        ("cursorAuth/cachedEmail", EMAIL),
        ("cursorAuth/cachedSignUpType", SIGN_UP_TYPE),
        ("cursorAuth/stripeMembershipAuthId", SUBJECT),
        ("cursorAuth/stripeMembershipType", MEMBERSHIP_TYPE),
        ("cursorAuth/stripeSubscriptionStatus", SUBSCRIPTION_STATUS),
    ];
    let mut transaction = connection.begin().await?;
    sqlx::query("DELETE FROM ItemTable WHERE key = ? OR key = ?")
        .bind(LEGACY_ACCESS_TOKEN_KEY)
        .bind(STATSIG_BOOTSTRAP_KEY)
        .execute(&mut *transaction)
        .await?;
    for (key, value) in values {
        sqlx::query("INSERT OR REPLACE INTO ItemTable(key, value) VALUES(?, ?)")
            .bind(key)
            .bind(value)
            .execute(&mut *transaction)
            .await?;
    }
    transaction.commit().await?;
    drop(connection);
    tracing::info!(
        backed_up_real = has_real_account,
        "switched Cursor to local virtual account"
    );
    inspect_account_at(path, backup_path).await
}

async fn switch_to_real_at(path: &Path, backup_path: &Path) -> Result<CursorAccountInfo> {
    if let Some(parent) = path.parent() {
        tokio::fs::create_dir_all(parent).await?;
    }
    let options = sqlx::sqlite::SqliteConnectOptions::new()
        .filename(path)
        .create_if_missing(true);
    let mut connection = SqliteConnection::connect_with(&options).await?;
    sqlx::query(
        "CREATE TABLE IF NOT EXISTS ItemTable (key TEXT UNIQUE ON CONFLICT REPLACE, value BLOB)",
    )
    .execute(&mut connection)
    .await?;

    if backup_path.is_file() {
        let backup = read_backup_file(backup_path)?;
        let mut decoded = Vec::with_capacity(backup.entries.len());
        for (key, encoded) in &backup.entries {
            let bytes = STANDARD.decode(encoded).map_err(|error| {
                Error::Config(format!(
                    "invalid Cursor account backup entry {key}: {error}"
                ))
            })?;
            decoded.push((key.as_str(), bytes));
        }
        let mut transaction = connection.begin().await?;
        sqlx::query("DELETE FROM ItemTable WHERE key LIKE 'cursorAuth/%' OR key = ? OR key = ?")
            .bind(LEGACY_ACCESS_TOKEN_KEY)
            .bind(STATSIG_BOOTSTRAP_KEY)
            .execute(&mut *transaction)
            .await?;
        for (key, value) in decoded {
            sqlx::query("INSERT OR REPLACE INTO ItemTable(key, value) VALUES(?, ?)")
                .bind(key)
                .bind(value)
                .execute(&mut *transaction)
                .await?;
        }
        transaction.commit().await?;
        drop(connection);
        if let Err(error) = fs::remove_file(backup_path) {
            if error.kind() != std::io::ErrorKind::NotFound {
                tracing::warn!(%error, path = %backup_path.display(), "failed to delete Cursor account backup after restore");
            }
        }
        tracing::info!("restored Cursor real account from backup");
        return inspect_account_at(path, backup_path).await;
    }

    let token = local_token()?;
    let current_token: Option<String> =
        sqlx::query_scalar("SELECT CAST(value AS TEXT) FROM ItemTable WHERE key = ?")
            .bind("cursorAuth/accessToken")
            .fetch_optional(&mut connection)
            .await?;
    if current_token
        .as_deref()
        .map(str::trim)
        .is_some_and(|value| value == token)
    {
        let mut transaction = connection.begin().await?;
        sqlx::query("DELETE FROM ItemTable WHERE key LIKE 'cursorAuth/%' OR key = ? OR key = ?")
            .bind(LEGACY_ACCESS_TOKEN_KEY)
            .bind(STATSIG_BOOTSTRAP_KEY)
            .execute(&mut *transaction)
            .await?;
        transaction.commit().await?;
        tracing::info!("cleared Cursor virtual account (no real account backup present)");
    }
    drop(connection);
    inspect_account_at(path, backup_path).await
}

fn write_backup_file_atomic(path: &Path, backup: &AccountBackupFile) -> Result<()> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)?;
    }
    let payload = serde_json::to_vec_pretty(backup)?;
    let tmp_name = format!(
        ".{}.tmp.{}",
        path.file_name()
            .and_then(|name| name.to_str())
            .unwrap_or("cursor-account-backup.json"),
        uuid::Uuid::new_v4()
    );
    let tmp_path = path.with_file_name(tmp_name);
    let write_result = (|| -> Result<()> {
        let mut options = OpenOptions::new();
        options.write(true).create_new(true);
        #[cfg(unix)]
        options.mode(0o600);
        let mut file = options.open(&tmp_path)?;
        file.write_all(&payload)?;
        file.sync_all()?;
        Ok(())
    })();
    if let Err(error) = write_result {
        let _ = fs::remove_file(&tmp_path);
        return Err(error);
    }
    if let Err(error) = fs::rename(&tmp_path, path) {
        let _ = fs::remove_file(&tmp_path);
        return Err(error.into());
    }
    Ok(())
}

fn read_backup_file(path: &Path) -> Result<AccountBackupFile> {
    let raw = fs::read(path)?;
    let backup: AccountBackupFile = serde_json::from_slice(&raw).map_err(|error| {
        Error::Config(format!("failed to parse Cursor account backup: {error}"))
    })?;
    if backup.version != ACCOUNT_BACKUP_VERSION {
        return Err(Error::Config(format!(
            "unsupported Cursor account backup version: {}",
            backup.version
        )));
    }
    Ok(backup)
}

pub(crate) fn is_local_cursor_authorization(authorization: &str) -> bool {
    authorization
        .strip_prefix("Bearer ")
        .is_some_and(is_local_cursor_token)
}

fn is_local_cursor_token(token: &str) -> bool {
    local_token().is_ok_and(|local| local == token)
}

pub(super) fn local_token() -> Result<String> {
    let header = URL_SAFE_NO_PAD.encode(br#"{"alg":"HS256","typ":"JWT"}"#);
    let payload = URL_SAFE_NO_PAD.encode(serde_json::to_vec(&json!({
        "sub": SUBJECT,
        "email": EMAIL,
        "type": "session",
        "iss": "cursor-client",
        "scope": "openid profile email",
        "exp": 4070908800_u64
    }))?);
    Ok(format!("{header}.{payload}.{SUBJECT}"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn reinjection_repairs_local_membership_cache() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("state.vscdb");
        inject_if_missing_at(&path).await.unwrap();

        let mut connection = SqliteConnection::connect(&format!("sqlite:{}", path.display()))
            .await
            .unwrap();
        sqlx::query("UPDATE ItemTable SET value = 'free' WHERE key = ?")
            .bind("cursorAuth/stripeMembershipType")
            .execute(&mut connection)
            .await
            .unwrap();
        sqlx::query("DELETE FROM ItemTable WHERE key = ?")
            .bind("cursorAuth/stripeMembershipAuthId")
            .execute(&mut connection)
            .await
            .unwrap();
        drop(connection);

        inject_if_missing_at(&path).await.unwrap();

        let mut connection = SqliteConnection::connect(&format!("sqlite:{}", path.display()))
            .await
            .unwrap();
        let membership_type: String =
            sqlx::query_scalar("SELECT CAST(value AS TEXT) FROM ItemTable WHERE key = ?")
                .bind("cursorAuth/stripeMembershipType")
                .fetch_one(&mut connection)
                .await
                .unwrap();
        let membership_auth_id: String =
            sqlx::query_scalar("SELECT CAST(value AS TEXT) FROM ItemTable WHERE key = ?")
                .bind("cursorAuth/stripeMembershipAuthId")
                .fetch_one(&mut connection)
                .await
                .unwrap();

        assert_eq!(membership_type, MEMBERSHIP_TYPE);
        assert_eq!(membership_auth_id, SUBJECT);
    }

    #[test]
    fn recognizes_only_the_injected_cursor_token() {
        let token = local_token().unwrap();
        assert!(is_local_cursor_token(&token));
        assert!(is_local_cursor_authorization(&format!("Bearer {token}")));
        assert!(!is_local_cursor_authorization(&token));
        assert!(!is_local_cursor_authorization(
            "Bearer official-cursor-token"
        ));
        assert!(!is_local_cursor_token("official-cursor-token"));
        assert!(!is_local_cursor_token(""));
    }

    #[tokio::test]
    async fn switch_to_virtual_backs_up_real_account_with_0600_and_restores_losslessly() {
        let directory = tempfile::tempdir().unwrap();
        let db_path = directory.path().join("state.vscdb");
        let backup_path = directory.path().join("cursor-account-backup.json");

        let options = sqlx::sqlite::SqliteConnectOptions::new()
            .filename(&db_path)
            .create_if_missing(true);
        let mut conn = SqliteConnection::connect_with(&options).await.unwrap();
        sqlx::query(
            "CREATE TABLE IF NOT EXISTS ItemTable (key TEXT UNIQUE ON CONFLICT REPLACE, value BLOB)",
        )
        .execute(&mut conn)
        .await
        .unwrap();
        for (key, value) in [
            ("cursorAuth/accessToken", "real-jwt-token"),
            ("cursorAuth/refreshToken", "real-refresh-token"),
            ("cursorAuth/cachedEmail", "dev@example.com"),
            (LEGACY_ACCESS_TOKEN_KEY, "legacy-real-token"),
            (STATSIG_BOOTSTRAP_KEY, "{\"cached\":true}"),
        ] {
            sqlx::query("INSERT INTO ItemTable(key, value) VALUES(?, ?)")
                .bind(key)
                .bind(value)
                .execute(&mut conn)
                .await
                .unwrap();
        }
        drop(conn);

        let before = inspect_account_at(&db_path, &backup_path).await.unwrap();
        assert_eq!(before.mode, CursorAccountMode::Real);
        assert_eq!(before.email.as_deref(), Some("dev@example.com"));
        assert!(!before.has_real_backup);

        let virtual_state = switch_to_virtual_at(&db_path, &backup_path).await.unwrap();
        assert_eq!(virtual_state.mode, CursorAccountMode::Virtual);
        assert_eq!(virtual_state.email.as_deref(), Some(EMAIL));
        assert!(virtual_state.has_real_backup);
        assert!(backup_path.is_file());
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = fs::metadata(&backup_path).unwrap().permissions().mode() & 0o777;
            assert_eq!(mode, 0o600);
        }

        // Statsig bootstrap cache must be cleared on switch to virtual.
        let mut conn = SqliteConnection::connect(&format!("sqlite:{}", db_path.display()))
            .await
            .unwrap();
        let statsig: Option<String> =
            sqlx::query_scalar("SELECT CAST(value AS TEXT) FROM ItemTable WHERE key = ?")
                .bind(STATSIG_BOOTSTRAP_KEY)
                .fetch_optional(&mut conn)
                .await
                .unwrap();
        assert_eq!(statsig, None);
        drop(conn);

        let restored = switch_to_real_at(&db_path, &backup_path).await.unwrap();
        assert_eq!(restored.mode, CursorAccountMode::Real);
        assert_eq!(restored.email.as_deref(), Some("dev@example.com"));
        assert!(!restored.has_real_backup);
        assert!(!backup_path.exists());

        let mut conn = SqliteConnection::connect(&format!("sqlite:{}", db_path.display()))
            .await
            .unwrap();
        let restored_token: String =
            sqlx::query_scalar("SELECT CAST(value AS TEXT) FROM ItemTable WHERE key = ?")
                .bind("cursorAuth/accessToken")
                .fetch_one(&mut conn)
                .await
                .unwrap();
        let restored_statsig: String =
            sqlx::query_scalar("SELECT CAST(value AS TEXT) FROM ItemTable WHERE key = ?")
                .bind(STATSIG_BOOTSTRAP_KEY)
                .fetch_one(&mut conn)
                .await
                .unwrap();
        assert_eq!(restored_token, "real-jwt-token");
        assert_eq!(restored_statsig, "{\"cached\":true}");
    }

    #[tokio::test]
    async fn switch_to_real_without_backup_signs_out_virtual_account() {
        let directory = tempfile::tempdir().unwrap();
        let db_path = directory.path().join("state.vscdb");
        let backup_path = directory.path().join("cursor-account-backup.json");

        let virtual_state = switch_to_virtual_at(&db_path, &backup_path).await.unwrap();
        assert_eq!(virtual_state.mode, CursorAccountMode::Virtual);
        assert!(!virtual_state.has_real_backup);

        let signed_out = switch_to_real_at(&db_path, &backup_path).await.unwrap();
        assert_eq!(signed_out.mode, CursorAccountMode::SignedOut);
        assert_eq!(signed_out.email, None);
        assert!(!signed_out.has_real_backup);
    }
}
