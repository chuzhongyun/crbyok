//! Installs and manages the local certificate authority.
use std::{
    fs::{self, OpenOptions},
    io::Write,
    path::{Path, PathBuf},
};

#[cfg(any(target_os = "linux", test))]
mod linux;

#[derive(Clone, Debug, Default, serde::Serialize)]
pub struct LinuxCaTrustStatus {
    pub supported: bool,
    pub argv_path: Option<PathBuf>,
    pub authority_configured: bool,
    pub nss_available: bool,
    pub nss_trusted: bool,
    pub nss_note: Option<String>,
    pub system_trusted: bool,
}

#[cfg(target_os = "macos")]
use std::process::Command;

#[cfg(target_os = "windows")]
mod windows;

#[cfg(unix)]
use std::os::unix::fs::PermissionsExt;

use rcgen::{
    BasicConstraints, CertificateParams, DistinguishedName, DnType, IsCa, Issuer, KeyPair,
    KeyUsagePurpose, RsaKeySize, PKCS_RSA_SHA256,
};
#[cfg(target_os = "macos")]
use sha1::{Digest, Sha1};
use time::{Duration, OffsetDateTime};
use x509_parser::prelude::FromDer;

use crate::{config::managed_data_dir, Error, Result};

use super::CaState;

#[derive(Clone)]
pub struct CaManager {
    dir: PathBuf,
}

pub struct LoadedCa {
    pub issuer: Issuer<'static, KeyPair>,
}

impl CaManager {
    pub fn managed() -> Result<Self> {
        Ok(Self {
            dir: managed_data_dir()?.join("ca"),
        })
    }

    /// Test-only constructor so actor tests never touch the real application
    /// data directory or its trust stores.
    #[cfg(test)]
    pub(crate) fn at(dir: PathBuf) -> Self {
        Self { dir }
    }

    pub fn certificate_path(&self) -> PathBuf {
        self.dir.join("ca.crt")
    }
    fn key_path(&self) -> PathBuf {
        self.dir.join("ca.key")
    }

    pub fn state(&self) -> Result<CaState> {
        let cert = fs::read_to_string(self.certificate_path());
        let key = fs::read_to_string(self.key_path());
        match (cert, key) {
            (Err(cert_error), Err(key_error))
                if cert_error.kind() == std::io::ErrorKind::NotFound
                    && key_error.kind() == std::io::ErrorKind::NotFound =>
            {
                Ok(CaState::Missing)
            }
            (Ok(cert), Ok(key)) => {
                if parse_issuer(&cert, &key).is_err() {
                    return Ok(CaState::Invalid);
                }
                Ok(if self.is_installed(&cert)? {
                    CaState::Ready
                } else {
                    CaState::Untrusted
                })
            }
            _ => Ok(CaState::Invalid),
        }
    }

    pub fn load(&self) -> Result<LoadedCa> {
        let cert = fs::read_to_string(self.certificate_path())?;
        let key = fs::read_to_string(self.key_path())?;
        Ok(LoadedCa {
            issuer: parse_issuer(&cert, &key)?,
        })
    }

    pub fn install_command(&self) -> Option<String> {
        let path = self
            .certificate_path()
            .to_string_lossy()
            .replace('\'', "'\\''");
        match std::env::consts::OS {
            "macos" => dirs::home_dir().map(|_| {
                format!(
                    "sudo security add-trusted-cert -d -r trustRoot -p ssl -k /Library/Keychains/System.keychain '{}'",
                    path
                )
            }),
            "windows" => Some(format!(
                "certutil -addstore -f Root \"{}\"",
                self.certificate_path().display()
            )),
            _ => None,
        }
    }

    pub fn initialize_local(&self) -> Result<()> {
        let _operation = lock_operation(&self.dir.join("initialize.lock"))?;
        match self.state()? {
            CaState::Invalid => {
                return Err(Error::Config("CA files are incomplete or invalid".into()))
            }
            CaState::Ready => return Ok(()),
            CaState::Missing => self.generate()?,
            CaState::Untrusted => {}
        }
        // 在 macOS / Windows 上自动尝试拉起系统原生授权窗安装信任；
        // 若用户取消或环境不支持弹窗，仅记录日志并返回 Ok，由前端降级展示手动命令兜底。
        #[cfg(all(not(test), any(target_os = "macos", target_os = "windows")))]
        if std::env::var_os("CRBYOK_SKIP_SYSTEM_CA_PROMPT").is_none() {
            if let Err(error) = install_system_trust(&self.certificate_path()) {
                tracing::warn!(%error, "native system CA trust prompt did not complete");
            }
        }
        Ok(())
    }

    /// Reinstalls CA trust across all platforms.
    ///
    /// Repairs missing or invalid CA files automatically; when `regenerate` is
    /// true, always generates a fresh CA keypair and certificate before
    /// reinstalling trust. Returns `true` when new CA files were generated.
    pub fn reinstall_local(&self, regenerate: bool) -> Result<bool> {
        let need_generate = {
            let _operation = lock_operation(&self.dir.join("initialize.lock"))?;
            let current_state = self.state()?;
            let need_generate =
                regenerate || matches!(current_state, CaState::Missing | CaState::Invalid);
            if need_generate {
                #[cfg(target_os = "linux")]
                if let Ok(trust) = linux::LinuxTrust::managed(&self.dir) {
                    let _ = trust.remove(&self.certificate_path());
                }
                self.generate()?;
            }
            need_generate
        };
        #[cfg(all(not(test), target_os = "linux"))]
        {
            linux::LinuxTrust::managed(&self.dir)?.install(&self.certificate_path(), true)?;
        }
        #[cfg(all(not(test), any(target_os = "macos", target_os = "windows")))]
        if std::env::var_os("CRBYOK_SKIP_SYSTEM_CA_PROMPT").is_none() {
            if let Err(error) = install_system_trust(&self.certificate_path()) {
                tracing::warn!(%error, "native system CA trust prompt did not complete");
            }
        }
        Ok(need_generate)
    }

    pub fn linux_user_trust_status(&self) -> Result<LinuxCaTrustStatus> {
        #[cfg(target_os = "linux")]
        return linux::LinuxTrust::managed(&self.dir)?.status(&self.certificate_path());
        #[cfg(not(target_os = "linux"))]
        Ok(LinuxCaTrustStatus::default())
    }

    /// Explicit user action: configures Cursor's per-user CA, optionally NSS.
    pub fn install_linux_user_trust(&self, import_nss: bool) -> Result<LinuxCaTrustStatus> {
        #[cfg(target_os = "linux")]
        {
            self.initialize_local()?;
            linux::LinuxTrust::managed(&self.dir)?.install(&self.certificate_path(), import_nss)
        }
        #[cfg(not(target_os = "linux"))]
        {
            let _ = import_nss;
            Err(Error::Config(
                "per-user CA configuration is supported on Linux".into(),
            ))
        }
    }

    pub fn remove_linux_user_trust(&self) -> Result<LinuxCaTrustStatus> {
        #[cfg(target_os = "linux")]
        return linux::LinuxTrust::managed(&self.dir)?.remove(&self.certificate_path());
        #[cfg(not(target_os = "linux"))]
        Err(Error::Config(
            "per-user CA configuration is supported on Linux".into(),
        ))
    }

    fn is_installed(&self, cert: &str) -> Result<bool> {
        #[cfg(target_os = "linux")]
        {
            let _ = cert;
            let status = self.linux_user_trust_status()?;
            Ok(status.authority_configured || status.nss_trusted || status.system_trusted)
        }
        #[cfg(target_os = "macos")]
        return is_installed(cert, &self.certificate_path());
        #[cfg(target_os = "windows")]
        return windows::is_installed(cert);
        #[cfg(not(any(target_os = "linux", target_os = "macos", target_os = "windows")))]
        {
            let _ = cert;
            Ok(false)
        }
    }

    fn generate(&self) -> Result<()> {
        fs::create_dir_all(&self.dir)?;
        #[cfg(unix)]
        fs::set_permissions(&self.dir, fs::Permissions::from_mode(0o700))?;

        let key = KeyPair::generate_rsa_for(&PKCS_RSA_SHA256, RsaKeySize::_3072)
            .map_err(|error| Error::Config(format!("generate CA key: {error}")))?;
        let mut params = CertificateParams::new(Vec::<String>::new())
            .map_err(|error| Error::Config(format!("create CA parameters: {error}")))?;
        let mut name = DistinguishedName::new();
        name.push(DnType::CommonName, "CR BYOK Local CA");
        name.push(DnType::OrganizationName, "CR BYOK");
        params.distinguished_name = name;
        params.is_ca = IsCa::Ca(BasicConstraints::Constrained(0));
        params.key_usages = vec![
            KeyUsagePurpose::DigitalSignature,
            KeyUsagePurpose::KeyCertSign,
            KeyUsagePurpose::CrlSign,
        ];
        params.not_before = OffsetDateTime::now_utc() - Duration::minutes(5);
        params.not_after = OffsetDateTime::now_utc() + Duration::days(3652);
        let cert = params
            .self_signed(&key)
            .map_err(|error| Error::Config(format!("generate CA certificate: {error}")))?;
        write_atomic(&self.key_path(), key.serialize_pem().as_bytes(), 0o600)?;
        write_atomic(&self.certificate_path(), cert.pem().as_bytes(), 0o644)?;
        Ok(())
    }
}

fn parse_issuer(cert: &str, key: &str) -> Result<Issuer<'static, KeyPair>> {
    let key =
        KeyPair::from_pem(key).map_err(|error| Error::Config(format!("parse CA key: {error}")))?;
    let pem = pem::parse(cert).map_err(|error| Error::Config(format!("parse CA PEM: {error}")))?;
    let (_, parsed) = x509_parser::certificate::X509Certificate::from_der(pem.contents())
        .map_err(|error| Error::Config(format!("parse CA X.509 certificate: {error}")))?;
    if parsed.public_key().subject_public_key.data.as_ref() != key.public_key_raw() {
        return Err(Error::Config(
            "CA certificate and private key do not match".into(),
        ));
    }
    if !parsed.validity().is_valid() {
        return Err(Error::Config(
            "CA certificate is outside its validity period".into(),
        ));
    }
    if !parsed
        .basic_constraints()
        .map_err(|error| Error::Config(format!("read CA constraints: {error}")))?
        .is_some_and(|constraints| constraints.value.ca)
    {
        return Err(Error::Config("certificate is not a CA".into()));
    }
    Issuer::from_ca_cert_pem(cert, key)
        .map_err(|error| Error::Config(format!("parse CA certificate: {error}")))
}

/// Serializes local integration actions with the running desktop's file updates.
pub(super) struct OperationLock(fs::File);

impl Drop for OperationLock {
    fn drop(&mut self) {
        // Explicit unlock also releases the open-description lock when another
        // thread has briefly inherited its descriptor while spawning a child.
        let _ = self.0.unlock();
    }
}

pub(super) fn lock_operation(path: &Path) -> Result<OperationLock> {
    regular_file_exists(path)?;
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)?;
    }
    let mut options = OpenOptions::new();
    options.read(true).write(true).create(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    let file = options.open(path)?;
    file.try_lock().map_err(|error| {
        Error::Config(format!(
            "another integration action is updating {}: {error}",
            path.display()
        ))
    })?;
    Ok(OperationLock(file))
}

/// Creates the temporary file privately from the first byte, then replaces the
/// destination on the same filesystem. Never follows a destination symlink.
pub(super) fn write_atomic(path: &Path, data: &[u8], mode: u32) -> Result<()> {
    write_atomic_with(path, data, mode, || Ok(()))
}

#[cfg(any(target_os = "linux", test))]
pub(super) fn write_atomic_checked(
    path: &Path,
    data: &[u8],
    mode: u32,
    expected: Option<&str>,
) -> Result<()> {
    write_atomic_with(path, data, mode, || {
        if read_optional(path)?.as_deref() != expected {
            return Err(Error::Config(format!(
                "file changed during configuration; left unchanged: {}",
                path.display()
            )));
        }
        Ok(())
    })
}

pub(super) fn write_atomic_with(
    path: &Path,
    data: &[u8],
    mode: u32,
    before_rename: impl FnOnce() -> Result<()>,
) -> Result<()> {
    regular_file_exists(path)?;
    let parent = path
        .parent()
        .ok_or_else(|| Error::Config("file has no parent".into()))?;
    fs::create_dir_all(parent)?;
    let temp = parent.join(format!(".crbyok-{}.tmp", uuid::Uuid::new_v4()));
    let result = (|| -> Result<()> {
        let mut options = OpenOptions::new();
        options.write(true).create_new(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            options.mode(mode);
        }
        let mut file = options.open(&temp)?;
        #[cfg(unix)]
        file.set_permissions(fs::Permissions::from_mode(mode))?;
        #[cfg(not(unix))]
        let _ = mode;
        file.write_all(data)?;
        file.sync_all()?;
        drop(file);
        before_rename()?;
        regular_file_exists(path)?;
        fs::rename(&temp, path)?;
        Ok(())
    })();
    if result.is_err() {
        let _ = fs::remove_file(&temp);
    }
    result
}

pub(super) fn regular_file_exists(path: &Path) -> Result<bool> {
    match fs::symlink_metadata(path) {
        Ok(metadata) if metadata.file_type().is_file() => Ok(true),
        Ok(_) => Err(Error::Config(format!(
            "refusing to change a symlink or non-regular file: {}",
            path.display()
        ))),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(false),
        Err(error) => Err(error.into()),
    }
}

#[cfg(any(target_os = "linux", test))]
pub(super) fn read_optional(path: &Path) -> Result<Option<String>> {
    if regular_file_exists(path)? {
        Ok(Some(fs::read_to_string(path)?))
    } else {
        Ok(None)
    }
}

#[cfg(all(not(test), target_os = "macos"))]
fn install_system_trust(cert_path: &Path) -> Result<()> {
    // 使用 AppleScript 的 `on run argv` + `quoted form of` 避免任何路径注入，
    // 直接唤起 macOS 原生管理员授权窗（支持密码 / Touch ID）。
    const SCRIPT: &str = concat!(
        "on run argv\n",
        "set certPath to item 1 of argv\n",
        "do shell script \"security add-trusted-cert -d -r trustRoot -p ssl -k /Library/Keychains/System.keychain \" & quoted form of certPath with administrator privileges\n",
        "end run",
    );
    let output = Command::new("osascript")
        .args(["-e", SCRIPT, "--"])
        .arg(cert_path)
        .output()?;
    if output.status.success() {
        Ok(())
    } else {
        let stderr = String::from_utf8_lossy(&output.stderr).trim().to_owned();
        Err(Error::Config(if stderr.is_empty() {
            "macOS CA trust authorization was cancelled or failed".into()
        } else {
            stderr
        }))
    }
}

#[cfg(all(not(test), target_os = "windows"))]
fn install_system_trust(cert_path: &Path) -> Result<()> {
    windows::install_user_root(cert_path)
}

#[cfg(target_os = "macos")]
fn fingerprint(cert: &str) -> Result<String> {
    let pem = pem::parse(cert).map_err(|error| Error::Config(format!("parse CA PEM: {error}")))?;
    Ok(hex::encode_upper(Sha1::digest(pem.contents())))
}

#[cfg(target_os = "macos")]
fn is_installed(cert: &str, path: &Path) -> Result<bool> {
    let fingerprint = fingerprint(cert)?;
    for keychain in ["login.keychain-db", "/Library/Keychains/System.keychain"] {
        let output = Command::new("security")
            .args(["find-certificate", "-a", "-Z", keychain])
            .output()?;
        if output.status.success() && String::from_utf8_lossy(&output.stdout).contains(&fingerprint)
        {
            // Presence in a keychain is insufficient: the user may have
            // explicitly disabled trust for this certificate.
            return Ok(Command::new("security")
                .args(["verify-cert", "-c"])
                .arg(path)
                .args(["-p", "ssl"])
                .output()?
                .status
                .success());
        }
    }
    Ok(false)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[cfg(unix)]
    #[test]
    fn operation_lock_releases_before_an_inherited_file_description_closes() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("integration.lock");
        let lock = lock_operation(&path).unwrap();
        assert!(lock_operation(&path).is_err());
        let inherited = lock.0.try_clone().unwrap();
        drop(lock);
        let next = lock_operation(&path).unwrap();
        drop(inherited);
        assert!(lock_operation(&path).is_err());
        drop(next);
        assert!(lock_operation(&path).is_ok());
    }

    #[test]
    fn checked_atomic_replacement_keeps_external_changes_and_cleans_temporary_files() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("argv.json");
        fs::write(&path, "foreign edit").unwrap();
        assert!(write_atomic_checked(&path, b"managed", 0o600, Some("original")).is_err());
        assert_eq!(fs::read_to_string(&path).unwrap(), "foreign edit");
        assert_eq!(fs::read_dir(directory.path()).unwrap().count(), 1);
        write_atomic_checked(&path, b"managed", 0o600, Some("foreign edit")).unwrap();
        assert_eq!(fs::read_to_string(path).unwrap(), "managed");
    }

    #[cfg(unix)]
    #[test]
    fn a_destination_replaced_with_a_symlink_during_write_is_preserved() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("managed");
        let foreign = directory.path().join("foreign");
        fs::write(&foreign, "user data").unwrap();
        assert!(write_atomic_with(&path, b"managed", 0o600, || {
            std::os::unix::fs::symlink(&foreign, &path)?;
            Ok(())
        })
        .is_err());
        assert_eq!(fs::read_to_string(foreign).unwrap(), "user data");
        assert!(fs::symlink_metadata(path).unwrap().file_type().is_symlink());
        assert_eq!(fs::read_dir(directory.path()).unwrap().count(), 2);
    }

    #[test]
    fn reinstall_local_repairs_invalid_keeps_valid_and_rotates_on_regenerate() {
        let directory = tempfile::tempdir().unwrap();
        let manager = CaManager::at(directory.path().join("ca"));

        // 1. Missing CA -> auto-generates even when regenerate is false.
        assert!(matches!(manager.state().unwrap(), CaState::Missing));
        assert!(manager.reinstall_local(false).unwrap());
        let first_cert = fs::read_to_string(manager.certificate_path()).unwrap();
        let first_key = fs::read_to_string(manager.key_path()).unwrap();
        assert!(manager.load().is_ok());

        // 2. Existing valid CA with regenerate=false -> keeps certificate intact.
        assert!(!manager.reinstall_local(false).unwrap());
        assert_eq!(
            fs::read_to_string(manager.certificate_path()).unwrap(),
            first_cert
        );
        assert_eq!(fs::read_to_string(manager.key_path()).unwrap(), first_key);

        // 3. Existing valid CA with regenerate=true -> replaces keypair and certificate.
        assert!(manager.reinstall_local(true).unwrap());
        let rotated_cert = fs::read_to_string(manager.certificate_path()).unwrap();
        let rotated_key = fs::read_to_string(manager.key_path()).unwrap();
        assert_ne!(rotated_cert, first_cert);
        assert_ne!(rotated_key, first_key);
        assert!(manager.load().is_ok());

        // 4. Corrupted CA files with regenerate=false -> repairs automatically.
        fs::write(manager.certificate_path(), "not-a-valid-pem").unwrap();
        assert!(matches!(manager.state().unwrap(), CaState::Invalid));
        assert!(manager.reinstall_local(false).unwrap());
        assert!(manager.load().is_ok());
    }
}
