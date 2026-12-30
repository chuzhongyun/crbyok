//! Stores secrets using single-master-key envelope encryption.
//!
//! A single 256-bit master key lives in the operating system credential store
//! (`dev.crbyok.desktop` / `vault/master_key`). All model API keys, the
//! outbound proxy password, and the external API key are encrypted with
//! AES-256-GCM under that key and persisted in an owner-only local vault file
//! (`vault.enc`). SQLite still stores only opaque references and `has_secret`
//! flags, while macOS Keychain prompts are consolidated to at most one per
//! binary signature instead of once per model.
use std::{
    collections::{BTreeMap, HashMap},
    env, fs,
    io::Write,
    path::{Path, PathBuf},
    sync::Arc,
};

#[cfg(unix)]
use std::os::unix::fs::OpenOptionsExt;

use aws_lc_rs::{
    aead::{Aad, LessSafeKey, Nonce, UnboundKey, AES_256_GCM},
    rand as crypto_rand,
};
use parking_lot::Mutex;

use crate::{Error, Result};

/// Credential service name. Matches the Tauri bundle identifier so a stale
/// entry can still be traced to this product after an uninstall.
const SERVICE: &str = "dev.crbyok.desktop";
/// Single OS credential entry holding the hex-encoded 256-bit vault master key.
const MASTER_KEY_ACCOUNT: &str = "vault/master_key";
/// Selecting the environment or memory backend is explicit: it is never inferred.
const VAULT_ENV_VAR: &str = "CRBYOK_SECRET_VAULT";

const VAULT_HEADER: &[u8; 8] = b"CRBYOK01";
const MASTER_KEY_LEN: usize = 32;
const NONCE_LEN: usize = 12;

/// Account names, prefixed by purpose so two kinds of secret cannot collide.
pub fn provider_account(secret_ref: &str) -> String {
    format!("provider/{secret_ref}")
}

pub fn model_account(secret_ref: &str) -> String {
    format!("model/{secret_ref}")
}

pub const PROXY_PASSWORD_ACCOUNT: &str = "proxy/password";
pub const EXTERNAL_API_KEY_ACCOUNT: &str = "external_api/api_key";
pub const REMOTE_IDENTITY_KEY_ACCOUNT: &str = "remote/identity_ed25519";
pub(crate) const REMOTE_WEB_KEY_ACCOUNT: &str = "remote/web_identity_v1";
pub const REMOTE_NOTIFY_SECRET_ACCOUNT: &str = "remote/notify_secret";

pub fn harness_token_account(harness_id: &str) -> String {
    format!("harness/{harness_id}/token")
}

/// Where a secret lives. Implementations are synchronous; callers on async
/// paths must wrap them in `tokio::task::spawn_blocking`.
pub trait SecretVault: Send + Sync {
    fn set(&self, account: &str, value: &str) -> Result<()>;
    /// Returns `None` when the entry does not exist, so callers can tell a
    /// missing secret apart from a backend failure.
    fn get(&self, account: &str) -> Result<Option<String>>;
    fn delete(&self, account: &str) -> Result<()>;
    /// Short description of where secrets are kept, shown in the settings UI.
    fn describe(&self) -> &'static str;
    /// False when secrets are not persisted (the environment backend).
    fn is_persistent(&self) -> bool {
        true
    }
}

/// Backing store for the single 256-bit master key.
trait MasterKeyStore: Send + Sync {
    fn load(&self) -> Result<Option<[u8; MASTER_KEY_LEN]>>;
    fn save(&self, key: &[u8; MASTER_KEY_LEN]) -> Result<()>;
    fn describe(&self) -> &'static str;
}

/// Stores the single master key in the OS credential store.
struct KeyringMasterKeyStore;

impl MasterKeyStore for KeyringMasterKeyStore {
    fn load(&self) -> Result<Option<[u8; MASTER_KEY_LEN]>> {
        match keyring::Entry::new(SERVICE, MASTER_KEY_ACCOUNT)
            .map_err(vault_error)?
            .get_password()
        {
            Ok(encoded) => decode_master_key(&encoded).map(Some),
            Err(keyring::Error::NoEntry) => Ok(None),
            Err(error) => Err(vault_error(error)),
        }
    }

    fn save(&self, key: &[u8; MASTER_KEY_LEN]) -> Result<()> {
        let entry = keyring::Entry::new(SERVICE, MASTER_KEY_ACCOUNT).map_err(vault_error)?;
        entry.set_password(&hex::encode(key)).map_err(vault_error)
    }

    fn describe(&self) -> &'static str {
        if cfg!(target_os = "macos") {
            "macOS Keychain"
        } else if cfg!(target_os = "windows") {
            "Windows Credential Manager"
        } else {
            "Linux Secret Service"
        }
    }
}

#[derive(Default)]
struct EnvelopeState {
    master_key: Option<[u8; MASTER_KEY_LEN]>,
    entries: Option<BTreeMap<String, String>>,
}

/// Encrypts all secrets into one local file under a single OS-backed master key.
///
/// Unlocking is serialized by a single mutex and cached in memory for the life
/// of the process so concurrent reads or writes touch the OS credential store
/// at most once.
struct EnvelopeVault {
    path: PathBuf,
    key_store: Arc<dyn MasterKeyStore>,
    state: Mutex<EnvelopeState>,
}

impl EnvelopeVault {
    fn new(path: PathBuf, key_store: Arc<dyn MasterKeyStore>) -> Self {
        Self {
            path,
            key_store,
            state: Mutex::new(EnvelopeState::default()),
        }
    }

    /// Loads and decrypts the on-disk vault into `state` if it exists.
    ///
    /// Returns `Ok(false)` when no vault file exists yet so read/delete calls
    /// on a clean install do not trigger an OS credential prompt.
    fn load_if_present(&self, state: &mut EnvelopeState) -> Result<bool> {
        if state.entries.is_some() {
            return Ok(true);
        }
        let metadata = match fs::symlink_metadata(&self.path) {
            Ok(metadata) => metadata,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(false),
            Err(error) => return Err(Error::Io(error)),
        };
        if metadata.file_type().is_symlink() || !metadata.is_file() {
            return Err(Error::Config(format!(
                "credential vault path must be a regular file, not a symlink: {}",
                self.path.display()
            )));
        }
        let raw = fs::read(&self.path)?;
        let key = match state.master_key {
            Some(key) => key,
            None => {
                let loaded = self.key_store.load()?.ok_or_else(|| {
                    Error::Config(format!(
                        "encrypted credential vault exists at {}, but its master key is missing from {}",
                        self.path.display(),
                        self.key_store.describe()
                    ))
                })?;
                state.master_key = Some(loaded);
                loaded
            }
        };
        let entries = decrypt_entries(&key, &raw)?;
        state.entries = Some(entries);
        Ok(true)
    }

    /// Returns the cached master key, loading or creating it once if needed.
    fn ensure_master_key(&self, state: &mut EnvelopeState) -> Result<[u8; MASTER_KEY_LEN]> {
        if let Some(key) = state.master_key {
            return Ok(key);
        }
        if let Some(existing) = self.key_store.load()? {
            state.master_key = Some(existing);
            return Ok(existing);
        }
        let mut generated = [0u8; MASTER_KEY_LEN];
        crypto_rand::fill(&mut generated)
            .map_err(|_| Error::Config("failed to generate credential vault master key".into()))?;
        self.key_store.save(&generated)?;
        state.master_key = Some(generated);
        Ok(generated)
    }
}

impl SecretVault for EnvelopeVault {
    fn set(&self, account: &str, value: &str) -> Result<()> {
        let mut state = self.state.lock();
        let _ = self.load_if_present(&mut state)?;
        let key = self.ensure_master_key(&mut state)?;
        let mut next = state.entries.clone().unwrap_or_default();
        next.insert(account.to_owned(), value.to_owned());
        let ciphertext = encrypt_entries(&key, &next)?;
        write_encrypted_atomic(&self.path, &ciphertext)?;
        state.entries = Some(next);
        Ok(())
    }

    fn get(&self, account: &str) -> Result<Option<String>> {
        let mut state = self.state.lock();
        if !self.load_if_present(&mut state)? {
            return Ok(None);
        }
        Ok(state
            .entries
            .as_ref()
            .and_then(|entries| entries.get(account))
            .cloned())
    }

    fn delete(&self, account: &str) -> Result<()> {
        let mut state = self.state.lock();
        if !self.load_if_present(&mut state)? {
            return Ok(());
        }
        let Some(current) = state.entries.as_ref() else {
            return Ok(());
        };
        if !current.contains_key(account) {
            return Ok(());
        }
        let mut next = current.clone();
        next.remove(account);
        let key = self.ensure_master_key(&mut state)?;
        let ciphertext = encrypt_entries(&key, &next)?;
        write_encrypted_atomic(&self.path, &ciphertext)?;
        state.entries = Some(next);
        Ok(())
    }

    fn describe(&self) -> &'static str {
        self.key_store.describe()
    }
}

fn decode_master_key(encoded: &str) -> Result<[u8; MASTER_KEY_LEN]> {
    let bytes = hex::decode(encoded.trim())
        .map_err(|error| Error::Config(format!("invalid vault master key encoding: {error}")))?;
    bytes
        .try_into()
        .map_err(|_| Error::Config("invalid vault master key length".into()))
}

fn encrypt_entries(
    key_bytes: &[u8; MASTER_KEY_LEN],
    entries: &BTreeMap<String, String>,
) -> Result<Vec<u8>> {
    let mut payload = serde_json::to_vec(entries)?;
    let mut nonce_bytes = [0u8; NONCE_LEN];
    crypto_rand::fill(&mut nonce_bytes)
        .map_err(|_| Error::Config("failed to generate credential vault nonce".into()))?;
    let unbound = UnboundKey::new(&AES_256_GCM, key_bytes)
        .map_err(|_| Error::Config("failed to initialize credential vault cipher".into()))?;
    let key = LessSafeKey::new(unbound);
    key.seal_in_place_append_tag(
        Nonce::assume_unique_for_key(nonce_bytes),
        Aad::from(VAULT_HEADER.as_slice()),
        &mut payload,
    )
    .map_err(|_| Error::Config("failed to encrypt credential vault".into()))?;

    let mut out = Vec::with_capacity(VAULT_HEADER.len() + NONCE_LEN + payload.len());
    out.extend_from_slice(VAULT_HEADER);
    out.extend_from_slice(&nonce_bytes);
    out.extend_from_slice(&payload);
    Ok(out)
}

fn decrypt_entries(
    key_bytes: &[u8; MASTER_KEY_LEN],
    raw: &[u8],
) -> Result<BTreeMap<String, String>> {
    let min_len = VAULT_HEADER.len() + NONCE_LEN + AES_256_GCM.tag_len();
    if raw.len() < min_len || &raw[..VAULT_HEADER.len()] != VAULT_HEADER {
        return Err(Error::Config(
            "credential vault file is corrupted or has an unsupported format".into(),
        ));
    }
    let nonce_bytes: [u8; NONCE_LEN] = raw[VAULT_HEADER.len()..VAULT_HEADER.len() + NONCE_LEN]
        .try_into()
        .expect("nonce slice length checked");
    let mut ciphertext = raw[VAULT_HEADER.len() + NONCE_LEN..].to_vec();
    let unbound = UnboundKey::new(&AES_256_GCM, key_bytes)
        .map_err(|_| Error::Config("failed to initialize credential vault cipher".into()))?;
    let key = LessSafeKey::new(unbound);
    let plaintext = key
        .open_in_place(
            Nonce::assume_unique_for_key(nonce_bytes),
            Aad::from(VAULT_HEADER.as_slice()),
            &mut ciphertext,
        )
        .map_err(|_| {
            Error::Config(
                "failed to decrypt credential vault; the master key may not match or the file was modified"
                    .into(),
            )
        })?;
    serde_json::from_slice(plaintext).map_err(|error| {
        Error::Config(format!(
            "decrypted credential vault payload is invalid JSON: {error}"
        ))
    })
}

fn write_encrypted_atomic(path: &Path, data: &[u8]) -> Result<()> {
    if let Some(parent) = path.parent() {
        if !parent.as_os_str().is_empty() {
            fs::create_dir_all(parent)?;
        }
    }
    if let Ok(metadata) = fs::symlink_metadata(path) {
        if metadata.file_type().is_symlink() || !metadata.is_file() {
            return Err(Error::Config(format!(
                "credential vault path must be a regular file, not a symlink: {}",
                path.display()
            )));
        }
    }
    let file_name = path
        .file_name()
        .and_then(|name| name.to_str())
        .unwrap_or("vault.enc");
    let tmp_path = path.with_file_name(format!("{file_name}.{}.tmp", uuid::Uuid::new_v4()));
    let write_result = (|| -> Result<()> {
        let mut options = fs::OpenOptions::new();
        options.write(true).create_new(true);
        #[cfg(unix)]
        options.mode(0o600);
        let mut file = options.open(&tmp_path)?;
        file.write_all(data)?;
        file.sync_all()?;
        Ok(())
    })();
    if let Err(error) = write_result {
        let _ = fs::remove_file(&tmp_path);
        return Err(error);
    }
    if let Err(error) = fs::rename(&tmp_path, path) {
        let _ = fs::remove_file(&tmp_path);
        return Err(Error::Io(error));
    }
    Ok(())
}

/// Process-local store for tests and CI, where no credential store exists.
#[derive(Default)]
pub struct MemoryVault {
    entries: Mutex<HashMap<String, String>>,
}

impl SecretVault for MemoryVault {
    fn set(&self, account: &str, value: &str) -> Result<()> {
        self.entries
            .lock()
            .insert(account.to_owned(), value.to_owned());
        Ok(())
    }

    fn get(&self, account: &str) -> Result<Option<String>> {
        Ok(self.entries.lock().get(account).cloned())
    }

    fn delete(&self, account: &str) -> Result<()> {
        self.entries.lock().remove(account);
        Ok(())
    }

    fn describe(&self) -> &'static str {
        "in-memory (not persisted)"
    }

    fn is_persistent(&self) -> bool {
        false
    }
}

/// Reads secrets from `CRBYOK_SECRET_<ACCOUNT>` variables and never writes.
///
/// This is the explicit fallback for Linux hosts without a Secret Service. It
/// is only selected when the user asks for it, because a silent downgrade would
/// lose every credential on the next restart.
pub struct EnvVault;

impl EnvVault {
    fn variable(account: &str) -> String {
        let suffix: String = account
            .chars()
            .map(|character| {
                if character.is_ascii_alphanumeric() {
                    character.to_ascii_uppercase()
                } else {
                    '_'
                }
            })
            .collect();
        format!("CRBYOK_SECRET_{suffix}")
    }
}

impl SecretVault for EnvVault {
    fn set(&self, account: &str, _value: &str) -> Result<()> {
        Err(Error::Config(format!(
            "the environment credential backend is read-only; set {} instead of saving from the app",
            Self::variable(account)
        )))
    }

    fn get(&self, account: &str) -> Result<Option<String>> {
        Ok(env::var(Self::variable(account))
            .ok()
            .filter(|value| !value.is_empty()))
    }

    fn delete(&self, account: &str) -> Result<()> {
        Err(Error::Config(format!(
            "the environment credential backend is read-only; unset {} to remove this secret",
            Self::variable(account)
        )))
    }

    fn describe(&self) -> &'static str {
        "environment variables (read-only, not persisted)"
    }

    fn is_persistent(&self) -> bool {
        false
    }
}

/// Picks the credential backend for this process.
///
/// A missing credential store is not fatal: the app still starts, and the
/// operations that need a secret report why they cannot run. What is never
/// allowed is falling back to plaintext storage.
pub fn open(vault_path: Option<PathBuf>) -> Arc<dyn SecretVault> {
    if matches!(env::var(VAULT_ENV_VAR).as_deref(), Ok("memory")) {
        return Arc::new(MemoryVault::default());
    }
    let Some(vault_path) = vault_path else {
        return Arc::new(MemoryVault::default());
    };
    match keyring::Entry::store_status() {
        Ok(()) => Arc::new(EnvelopeVault::new(
            vault_path,
            Arc::new(KeyringMasterKeyStore),
        )),
        Err(error) => {
            if matches!(env::var(VAULT_ENV_VAR).as_deref(), Ok("env")) {
                tracing::warn!(
                    %error,
                    "credential store unavailable; using the read-only environment backend"
                );
                return Arc::new(EnvVault);
            }
            tracing::error!(
                %error,
                "credential store unavailable; secrets cannot be saved until it is available or {VAULT_ENV_VAR}=env is set"
            );
            Arc::new(UnavailableVault {
                reason: error.to_string(),
            })
        }
    }
}

/// Returned when no credential store initialized at all.
struct UnavailableVault {
    reason: String,
}

impl SecretVault for UnavailableVault {
    fn set(&self, _account: &str, _value: &str) -> Result<()> {
        Err(self.error())
    }

    fn get(&self, _account: &str) -> Result<Option<String>> {
        Err(self.error())
    }

    fn delete(&self, _account: &str) -> Result<()> {
        Err(self.error())
    }

    fn describe(&self) -> &'static str {
        "unavailable"
    }

    fn is_persistent(&self) -> bool {
        false
    }
}

impl UnavailableVault {
    fn error(&self) -> Error {
        Error::Config(format!(
            "no OS credential store is available ({}); set {VAULT_ENV_VAR}=env to read secrets from the environment",
            self.reason
        ))
    }
}

fn vault_error(error: keyring::Error) -> Error {
    Error::Config(format!("credential store error: {error}"))
}

/// Mirrors a vault call onto a blocking thread.
pub async fn set_blocking(
    vault: Arc<dyn SecretVault>,
    account: String,
    value: String,
) -> Result<()> {
    tokio::task::spawn_blocking(move || vault.set(&account, &value))
        .await
        .map_err(join_error)?
}

pub async fn get_blocking(vault: Arc<dyn SecretVault>, account: String) -> Result<Option<String>> {
    tokio::task::spawn_blocking(move || vault.get(&account))
        .await
        .map_err(join_error)?
}

pub async fn delete_blocking(vault: Arc<dyn SecretVault>, account: String) -> Result<()> {
    tokio::task::spawn_blocking(move || vault.delete(&account))
        .await
        .map_err(join_error)?
}

fn join_error(error: tokio::task::JoinError) -> Error {
    Error::Store(format!("credential task failed: {error}"))
}

#[cfg(test)]
mod tests {
    use std::sync::atomic::{AtomicUsize, Ordering};

    use super::*;

    #[derive(Default)]
    struct MockKeyStore {
        key: Mutex<Option<[u8; MASTER_KEY_LEN]>>,
        loads: AtomicUsize,
        saves: AtomicUsize,
    }

    impl MasterKeyStore for MockKeyStore {
        fn load(&self) -> Result<Option<[u8; MASTER_KEY_LEN]>> {
            self.loads.fetch_add(1, Ordering::SeqCst);
            Ok(*self.key.lock())
        }

        fn save(&self, key: &[u8; MASTER_KEY_LEN]) -> Result<()> {
            self.saves.fetch_add(1, Ordering::SeqCst);
            *self.key.lock() = Some(*key);
            Ok(())
        }

        fn describe(&self) -> &'static str {
            "mock keychain"
        }
    }

    #[test]
    fn memory_vault_round_trips_and_deletes() {
        let vault = MemoryVault::default();
        assert_eq!(vault.get("a").unwrap(), None);
        vault.set("a", "value").unwrap();
        assert_eq!(vault.get("a").unwrap().as_deref(), Some("value"));
        vault.delete("a").unwrap();
        assert_eq!(vault.get("a").unwrap(), None);
        // Deleting twice is not an error.
        vault.delete("a").unwrap();
    }

    #[test]
    fn env_vault_is_read_only_and_names_variables_by_account() {
        let vault = EnvVault;
        assert!(!vault.is_persistent());
        assert!(vault.set("model/abc", "value").is_err());
        assert!(vault.delete("model/abc").is_err());
        assert_eq!(
            EnvVault::variable("model/abc-123"),
            "CRBYOK_SECRET_MODEL_ABC_123"
        );
    }

    #[test]
    fn account_names_keep_purposes_apart() {
        assert_eq!(model_account("abc"), "model/abc");
        assert_ne!(model_account("x"), PROXY_PASSWORD_ACCOUNT);
        assert_ne!(PROXY_PASSWORD_ACCOUNT, EXTERNAL_API_KEY_ACCOUNT);
    }

    #[test]
    fn clean_install_reads_and_deletes_never_touch_master_key_store() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("vault.enc");
        let keys = Arc::new(MockKeyStore::default());
        let vault = EnvelopeVault::new(path, keys.clone());

        assert_eq!(vault.get(&model_account("m1")).unwrap(), None);
        assert_eq!(vault.get(PROXY_PASSWORD_ACCOUNT).unwrap(), None);
        vault.delete(EXTERNAL_API_KEY_ACCOUNT).unwrap();

        assert_eq!(keys.loads.load(Ordering::SeqCst), 0);
        assert_eq!(keys.saves.load(Ordering::SeqCst), 0);
    }

    #[test]
    fn envelope_vault_persists_multiple_secrets_with_single_keychain_unlock() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("vault.enc");
        let keys = Arc::new(MockKeyStore::default());

        // First launch: save several distinct secrets.
        let writer = EnvelopeVault::new(path.clone(), keys.clone());
        writer.set(&model_account("m1"), "sk-model-one").unwrap();
        writer.set(&model_account("m2"), "sk-model-two").unwrap();
        writer.set(PROXY_PASSWORD_ACCOUNT, "proxy-secret").unwrap();
        writer
            .set(EXTERNAL_API_KEY_ACCOUNT, "external-secret")
            .unwrap();

        assert_eq!(keys.saves.load(Ordering::SeqCst), 1);
        assert_eq!(keys.loads.load(Ordering::SeqCst), 1);

        // Plaintext secrets never appear on disk.
        let raw = fs::read(&path).unwrap();
        assert!(raw.starts_with(VAULT_HEADER));
        for secret in [
            "sk-model-one",
            "sk-model-two",
            "proxy-secret",
            "external-secret",
        ] {
            assert!(!raw.windows(secret.len()).any(|w| w == secret.as_bytes()));
        }

        // Simulated restart / reinstall: reading many secrets concurrently
        // unlocks the master key store at most once.
        keys.loads.store(0, Ordering::SeqCst);
        let reader = Arc::new(EnvelopeVault::new(path.clone(), keys.clone()));
        let handles: Vec<_> = [
            (model_account("m1"), "sk-model-one"),
            (model_account("m2"), "sk-model-two"),
            (PROXY_PASSWORD_ACCOUNT.to_owned(), "proxy-secret"),
            (EXTERNAL_API_KEY_ACCOUNT.to_owned(), "external-secret"),
        ]
        .into_iter()
        .map(|(account, expected)| {
            let reader = reader.clone();
            std::thread::spawn(move || {
                assert_eq!(reader.get(&account).unwrap().as_deref(), Some(expected));
            })
        })
        .collect();
        for handle in handles {
            handle.join().unwrap();
        }
        assert_eq!(keys.loads.load(Ordering::SeqCst), 1);

        // Deleting one secret persists across another restart without extra loads.
        reader.delete(&model_account("m1")).unwrap();
        assert_eq!(reader.get(&model_account("m1")).unwrap(), None);
        assert_eq!(keys.loads.load(Ordering::SeqCst), 1);

        let reopened = EnvelopeVault::new(path, keys);
        assert_eq!(reopened.get(&model_account("m1")).unwrap(), None);
        assert_eq!(
            reopened.get(&model_account("m2")).unwrap().as_deref(),
            Some("sk-model-two")
        );
    }

    #[test]
    fn envelope_vault_fails_closed_on_missing_key_or_tampered_ciphertext() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("vault.enc");
        let keys = Arc::new(MockKeyStore::default());

        let writer = EnvelopeVault::new(path.clone(), keys.clone());
        writer.set(&model_account("m1"), "sk-secret").unwrap();
        let original = fs::read(&path).unwrap();

        // Missing master key must fail closed and never clobber vault.enc.
        let empty_keys = Arc::new(MockKeyStore::default());
        let missing = EnvelopeVault::new(path.clone(), empty_keys);
        assert!(missing.get(&model_account("m1")).is_err());
        assert!(missing.set(&model_account("m2"), "sk-new").is_err());
        assert_eq!(fs::read(&path).unwrap(), original);

        // Tampered ciphertext must fail authentication.
        let mut tampered = original.clone();
        let last = tampered.len() - 1;
        tampered[last] ^= 0xFF;
        fs::write(&path, &tampered).unwrap();
        let corrupted = EnvelopeVault::new(path, keys);
        assert!(corrupted.get(&model_account("m1")).is_err());
    }

    #[cfg(unix)]
    #[test]
    fn envelope_vault_rejects_symlink_path() {
        let dir = tempfile::tempdir().unwrap();
        let target = dir.path().join("real.txt");
        fs::write(&target, b"not a vault").unwrap();
        let link = dir.path().join("vault.enc");
        std::os::unix::fs::symlink(&target, &link).unwrap();

        let keys = Arc::new(MockKeyStore::default());
        let vault = EnvelopeVault::new(link, keys);
        assert!(vault.get(&model_account("m1")).is_err());
        assert!(vault.set(&model_account("m1"), "sk-secret").is_err());
    }
}
