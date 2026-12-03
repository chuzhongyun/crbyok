//! Reversible Linux user trust: Cursor JSONC arguments and optional NSS.
use std::{
    fs,
    path::{Path, PathBuf},
    process::{Command, Output},
};

use jsonc_parser::cst::{CstInputValue, CstRootNode};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use sha2::{Digest, Sha256};

use super::{
    lock_operation, read_optional, write_atomic, write_atomic_checked, LinuxCaTrustStatus,
};
use crate::{Error, Result};

const AUTHORITY: &str = "certificate-authority";

pub(super) struct LinuxTrust {
    argv: PathBuf,
    argv_journal: PathBuf,
    nss_receipt: PathBuf,
    nss_database: PathBuf,
    certutil: Option<PathBuf>,
    system_bundles: Vec<PathBuf>,
}

#[derive(Deserialize, Serialize)]
struct ArgvJournal {
    path: PathBuf,
    original: Option<String>,
    before: Option<Value>,
    applied_text: String,
    authority: String,
    /// Reapplying after unrelated edits must not erase those edits on removal.
    restore_whole: bool,
}

#[derive(Deserialize, Serialize)]
struct NssReceipt {
    nickname: String,
    sha256: String,
}

impl LinuxTrust {
    #[cfg(target_os = "linux")]
    pub(super) fn managed(ca_dir: &Path) -> Result<Self> {
        let home = dirs::home_dir()
            .ok_or_else(|| Error::Config("cannot resolve user home directory".into()))?;
        let config = std::env::var_os("XDG_CONFIG_HOME")
            .map(PathBuf::from)
            .filter(|path| path.is_absolute())
            .unwrap_or_else(|| home.join(".config"));
        Ok(Self {
            argv: config.join("Cursor/argv.json"),
            argv_journal: ca_dir.join("linux-argv-journal.json"),
            nss_receipt: ca_dir.join("linux-nss.json"),
            nss_database: home.join(".pki/nssdb"),
            certutil: find_certutil(),
            system_bundles: [
                "/etc/ssl/certs/ca-certificates.crt",
                "/etc/pki/tls/certs/ca-bundle.crt",
                "/etc/ssl/ca-bundle.pem",
                "/etc/ssl/cert.pem",
            ]
            .into_iter()
            .map(PathBuf::from)
            .collect(),
        })
    }

    pub(super) fn status(&self, certificate: &Path) -> Result<LinuxCaTrustStatus> {
        let argv = self
            .read_argv_journal()?
            .map(|record| record.path)
            .unwrap_or_else(|| self.argv.clone());
        let der = fs::read(certificate)
            .ok()
            .and_then(|bytes| certificate_der(&bytes).ok());
        let mut status = LinuxCaTrustStatus {
            supported: true,
            argv_path: Some(argv.clone()),
            nss_available: self.certutil.is_some(),
            ..Default::default()
        };
        if let Some(der) = der {
            status.authority_configured = authority_matches(&argv, &der).unwrap_or(false);
            status.nss_trusted = self.nss_trusted(&der);
            status.system_trusted = self.system_bundles.iter().any(|path| {
                fs::read(path)
                    .ok()
                    .is_some_and(|bundle| bundle_contains(&bundle, &der))
            });
        }
        if self.certutil.is_none() {
            status.nss_note =
                Some("NSS certutil is unavailable; Cursor can use argv.json directly".into());
        }
        Ok(status)
    }

    pub(super) fn install(
        &self,
        certificate: &Path,
        import_nss: bool,
    ) -> Result<LinuxCaTrustStatus> {
        let _operation = lock_operation(&self.argv_journal.with_file_name("linux-trust.lock"))?;
        let certificate = certificate.canonicalize()?;
        certificate_der(&fs::read(&certificate)?)?;
        self.install_argv(&certificate)?;
        let nss_note = if import_nss {
            self.install_nss(&certificate)?
        } else {
            None
        };
        let mut status = self.status(&certificate)?;
        if nss_note.is_some() {
            status.nss_note = nss_note;
        }
        Ok(status)
    }

    fn install_argv(&self, certificate: &Path) -> Result<()> {
        let authority = certificate
            .to_str()
            .ok_or_else(|| Error::Config("CA certificate path is not valid UTF-8".into()))?;
        let previous = self.read_argv_journal()?;
        let path = previous
            .as_ref()
            .map(|record| &record.path)
            .unwrap_or(&self.argv);
        let original = read_optional(path)?;
        let root = parse_argv(original.as_deref().unwrap_or("{\n}\n"))?;
        let before = lookup(&root);
        if let Some(record) = previous.as_ref() {
            if before.as_ref() != Some(&Value::String(record.authority.clone()))
                && original != record.original
            {
                return Err(Error::Config("Cursor's CA argument was edited; remove the managed configuration before applying it again".into()));
            }
        }
        set_authority(&root, Some(&Value::String(authority.into())))?;
        let applied_text = root.to_string();
        let restore_whole = previous.as_ref().is_none_or(|record| {
            record.restore_whole
                && (original.as_ref() == Some(&record.applied_text) || original == record.original)
        });
        let record = ArgvJournal {
            path: path.clone(),
            original: previous
                .as_ref()
                .map(|record| record.original.clone())
                .unwrap_or_else(|| original.clone()),
            before: previous
                .as_ref()
                .map(|record| record.before.clone())
                .unwrap_or(before),
            applied_text: applied_text.clone(),
            authority: authority.into(),
            restore_whole,
        };
        // The original is durable before Cursor's file changes.
        write_atomic(&self.argv_journal, &serde_json::to_vec(&record)?, 0o600)?;
        write_atomic_checked(
            path,
            applied_text.as_bytes(),
            existing_mode(path),
            original.as_deref(),
        )
    }

    pub(super) fn remove(&self, certificate: &Path) -> Result<LinuxCaTrustStatus> {
        let _operation = lock_operation(&self.argv_journal.with_file_name("linux-trust.lock"))?;
        if let Some(record) = self.read_argv_journal()? {
            if let Some(current) = read_optional(&record.path)? {
                if current == record.applied_text && record.restore_whole {
                    match &record.original {
                        Some(original) => write_atomic_checked(
                            &record.path,
                            original.as_bytes(),
                            existing_mode(&record.path),
                            Some(&current),
                        )?,
                        None => fs::remove_file(&record.path)?,
                    }
                } else {
                    let root = parse_argv(&current)?;
                    // Preserve an authority the user changed, and every unrelated edit.
                    if lookup(&root) == Some(Value::String(record.authority)) {
                        set_authority(&root, record.before.as_ref())?;
                        write_atomic_checked(
                            &record.path,
                            root.to_string().as_bytes(),
                            existing_mode(&record.path),
                            Some(&current),
                        )?;
                    }
                }
            }
            fs::remove_file(&self.argv_journal)?;
        }
        self.remove_nss()?;
        self.status(certificate)
    }

    fn read_argv_journal(&self) -> Result<Option<ArgvJournal>> {
        read_optional(&self.argv_journal)?
            .map(|text| serde_json::from_str(&text).map_err(Into::into))
            .transpose()
    }

    fn database_spec(&self) -> String {
        let kind = if self.nss_database.join("cert8.db").exists()
            && !self.nss_database.join("cert9.db").exists()
        {
            "dbm"
        } else {
            "sql"
        };
        format!("{kind}:{}", self.nss_database.display())
    }

    fn nss(&self, args: &[&str]) -> Option<Output> {
        Command::new(self.certutil.as_ref()?)
            .env("LC_ALL", "C")
            .args(["-d", &self.database_spec()])
            .args(args)
            .output()
            .ok()
    }

    fn nss_export(&self, nickname: &str) -> Option<Vec<u8>> {
        let output = self.nss(&["-L", "-n", nickname, "-a"])?;
        if !output.status.success() {
            return None;
        }
        certificate_der(&output.stdout).ok()
    }

    fn nss_listing(&self) -> Option<String> {
        let output = self.nss(&["-L"])?;
        output
            .status
            .success()
            .then(|| String::from_utf8_lossy(&output.stdout).into_owned())
    }

    fn nss_flags(&self, nickname: &str) -> Option<String> {
        nss_trust_flags(&self.nss_listing()?, nickname).map(str::to_string)
    }

    fn nss_trusted(&self, der: &[u8]) -> bool {
        if !self.nss_database.join("cert9.db").exists()
            && !self.nss_database.join("cert8.db").exists()
        {
            return false;
        }
        let nickname = nss_nickname(der);
        self.nss_export(&nickname).as_deref() == Some(der)
            && self
                .nss_flags(&nickname)
                .is_some_and(|flags| ssl_ca_trusted(&flags))
    }

    fn install_nss(&self, certificate: &Path) -> Result<Option<String>> {
        if self.certutil.is_none() {
            return Ok(Some(
                "NSS certutil is unavailable; argv.json was configured successfully".into(),
            ));
        }
        let der = certificate_der(&fs::read(certificate)?)?;
        let nickname = nss_nickname(&der);
        if let Some(existing) = self.nss_export(&nickname) {
            if existing == der
                && self
                    .nss_flags(&nickname)
                    .is_some_and(|flags| ssl_ca_trusted(&flags))
            {
                return Ok(None);
            }
            return Ok(Some(
                "An existing NSS entry is different or untrusted; it was left unchanged".into(),
            ));
        }
        if !self.nss_database.join("cert9.db").exists()
            && !self.nss_database.join("cert8.db").exists()
        {
            fs::create_dir_all(&self.nss_database)?;
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt;
                fs::set_permissions(&self.nss_database, fs::Permissions::from_mode(0o700))?;
            }
            if !self
                .nss(&["-N", "--empty-password"])
                .is_some_and(|output| output.status.success())
            {
                return Ok(Some(
                    "NSS database initialization failed; argv.json was configured successfully"
                        .into(),
                ));
            }
        }
        let Some(listing) = self.nss_listing() else {
            return Ok(Some(
                "NSS could not be queried; argv.json was configured successfully".into(),
            ));
        };
        if nss_trust_flags(&listing, &nickname).is_some() {
            return Ok(Some(
                "An existing NSS entry could not be exported; it was left unchanged".into(),
            ));
        }
        // Do not delete or replace a nickname. The digest also makes a
        // different application's human-readable nickname irrelevant.
        let receipt = NssReceipt {
            nickname: nickname.clone(),
            sha256: hex::encode(Sha256::digest(&der)),
        };
        if let Some(text) = read_optional(&self.nss_receipt)? {
            let previous: NssReceipt = serde_json::from_str(&text)?;
            if previous.nickname != receipt.nickname {
                return Ok(Some(
                    "A previous managed NSS entry must be removed before importing a different CA"
                        .into(),
                ));
            }
        }
        write_atomic(&self.nss_receipt, &serde_json::to_vec(&receipt)?, 0o600)?;
        let Some(cert_path) = certificate.to_str() else {
            return Err(Error::Config(
                "CA certificate path is not valid UTF-8".into(),
            ));
        };
        let imported = self
            .nss(&["-A", "-t", "C,,", "-n", &nickname, "-i", cert_path])
            .is_some_and(|output| output.status.success());
        Ok((!imported || !self.nss_trusted(&der)).then(|| {
            "NSS import could not be verified; argv.json was configured successfully".into()
        }))
    }

    fn remove_nss(&self) -> Result<()> {
        let Some(text) = read_optional(&self.nss_receipt)? else {
            return Ok(());
        };
        let receipt: NssReceipt = serde_json::from_str(&text)?;
        if self.certutil.is_none() {
            return Err(Error::Config("NSS certutil is required to remove the managed NSS entry; its receipt was kept for retry".into()));
        }
        let listing = self.nss_listing().ok_or_else(|| {
            Error::Config("could not query NSS; its ownership receipt was kept for retry".into())
        })?;
        if let Some(flags) = nss_trust_flags(&listing, &receipt.nickname) {
            let der = self.nss_export(&receipt.nickname).ok_or_else(|| {
                Error::Config(
                    "could not read the NSS certificate; its ownership receipt was kept for retry"
                        .into(),
                )
            })?;
            if hex::encode(Sha256::digest(&der)) == receipt.sha256
                && flags == "C,,"
                && !self
                    .nss(&["-D", "-n", &receipt.nickname])
                    .is_some_and(|output| output.status.success())
            {
                return Err(Error::Config(
                    "could not remove the managed NSS certificate".into(),
                ));
            }
            // A changed entry belongs to the user's current configuration.
        }
        fs::remove_file(&self.nss_receipt)?;
        Ok(())
    }
}

fn parse_argv(text: &str) -> Result<CstRootNode> {
    let root = CstRootNode::parse(text, &jsonc_parser::ParseOptions::default())
        .map_err(|error| Error::Config(format!("parse Cursor argv.json JSONC: {error}")))?;
    let object = root
        .object_value()
        .ok_or_else(|| Error::Config("Cursor argv.json must contain an object".into()))?;
    let count = object
        .properties()
        .iter()
        .filter(|property| {
            property
                .name()
                .is_some_and(|name| name.decoded_value().ok().as_deref() == Some(AUTHORITY))
        })
        .count();
    if count > 1 {
        return Err(Error::Config(
            "Cursor argv.json has duplicate certificate-authority properties".into(),
        ));
    }
    Ok(root)
}

fn lookup(root: &CstRootNode) -> Option<Value> {
    root.object_value()?
        .get(AUTHORITY)?
        .value()?
        .to_serde_value()
}

fn input(value: &Value) -> CstInputValue {
    match value {
        Value::Null => CstInputValue::Null,
        Value::Bool(value) => CstInputValue::Bool(*value),
        Value::Number(value) => CstInputValue::Number(value.to_string()),
        Value::String(value) => CstInputValue::String(value.clone()),
        Value::Array(values) => CstInputValue::Array(values.iter().map(input).collect()),
        Value::Object(values) => CstInputValue::Object(
            values
                .iter()
                .map(|(key, value)| (key.clone(), input(value)))
                .collect(),
        ),
    }
}

fn set_authority(root: &CstRootNode, value: Option<&Value>) -> Result<()> {
    let object = root
        .object_value()
        .ok_or_else(|| Error::Config("Cursor argv.json must contain an object".into()))?;
    match (object.get(AUTHORITY), value) {
        (Some(property), Some(value)) => property.set_value(input(value)),
        (None, Some(value)) => {
            object.append(AUTHORITY, input(value));
        }
        (Some(property), None) => property.remove(),
        (None, None) => {}
    }
    Ok(())
}

fn certificate_der(bytes: &[u8]) -> Result<Vec<u8>> {
    let certificates = pem::parse_many(bytes)
        .map_err(|error| Error::Config(format!("parse CA certificate: {error}")))?;
    let cert = certificates
        .into_iter()
        .find(|cert| cert.tag() == "CERTIFICATE")
        .ok_or_else(|| Error::Config("CA file contains no certificate".into()))?;
    // Parsing DER prevents a PEM-shaped marker from counting as trust.
    use x509_parser::prelude::FromDer;
    let (_, parsed) = x509_parser::certificate::X509Certificate::from_der(cert.contents())
        .map_err(|error| Error::Config(format!("parse CA X.509 certificate: {error}")))?;
    if !parsed.validity().is_valid()
        || !parsed
            .basic_constraints()
            .map_err(|error| Error::Config(error.to_string()))?
            .is_some_and(|constraints| constraints.value.ca)
    {
        return Err(Error::Config("certificate is not a valid CA".into()));
    }
    Ok(cert.into_contents())
}

fn bundle_contains(bundle: &[u8], expected: &[u8]) -> bool {
    pem::parse_many(bundle).is_ok_and(|certificates| {
        certificates
            .iter()
            .any(|cert| cert.tag() == "CERTIFICATE" && cert.contents() == expected)
    })
}

fn authority_matches(argv: &Path, expected: &[u8]) -> Result<bool> {
    let Some(text) = read_optional(argv)? else {
        return Ok(false);
    };
    let root = parse_argv(&text)?;
    let Some(Value::String(authority)) = lookup(&root) else {
        return Ok(false);
    };
    let path = Path::new(&authority);
    if !path.is_absolute() {
        return Ok(false);
    }
    // The configured path may differ, but the actual certificate must match.
    Ok(fs::read(path)
        .ok()
        .and_then(|bytes| certificate_der(&bytes).ok())
        .as_deref()
        == Some(expected))
}

fn nss_nickname(der: &[u8]) -> String {
    format!("CR BYOK Local CA {}", hex::encode(Sha256::digest(der)))
}

fn nss_trust_flags<'a>(listing: &'a str, nickname: &str) -> Option<&'a str> {
    listing.lines().find_map(|line| {
        let suffix = line.strip_prefix(nickname)?;
        if !suffix.starts_with(char::is_whitespace) {
            return None;
        }
        suffix.split_whitespace().next()
    })
}

fn ssl_ca_trusted(flags: &str) -> bool {
    flags.split(',').next().is_some_and(|ssl| ssl.contains('C'))
}

fn existing_mode(path: &Path) -> u32 {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::metadata(path)
            .map(|metadata| metadata.permissions().mode() & 0o777)
            .unwrap_or(0o600)
    }
    #[cfg(not(unix))]
    {
        let _ = path;
        0o600
    }
}

#[cfg(target_os = "linux")]
fn find_certutil() -> Option<PathBuf> {
    use std::os::unix::fs::PermissionsExt;
    std::env::split_paths(&std::env::var_os("PATH")?)
        .filter(|path| path.is_absolute())
        .map(|path| path.join("certutil"))
        .find(|path| {
            path.is_file()
                && fs::metadata(path)
                    .is_ok_and(|metadata| metadata.permissions().mode() & 0o111 != 0)
        })
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Fixture {
        _dir: tempfile::TempDir,
        trust: LinuxTrust,
        certificate: PathBuf,
    }

    impl Fixture {
        fn new() -> Self {
            let dir = tempfile::tempdir().unwrap();
            let root = dir.path();
            let certificate = root.join("CA with ' quote.crt");
            fs::write(&certificate, ca_pem()).unwrap();
            Self {
                trust: LinuxTrust {
                    argv: root.join("config/Cursor/argv.json"),
                    argv_journal: root.join("ca/linux-argv-journal.json"),
                    nss_receipt: root.join("ca/linux-nss.json"),
                    nss_database: root.join("nssdb"),
                    certutil: None,
                    system_bundles: vec![root.join("system-bundle.crt")],
                },
                certificate,
                _dir: dir,
            }
        }
        fn argv(&self, text: &str) {
            fs::create_dir_all(self.trust.argv.parent().unwrap()).unwrap();
            fs::write(&self.trust.argv, text).unwrap();
        }
    }

    fn ca_pem() -> String {
        let key = rcgen::KeyPair::generate().unwrap();
        let mut params = rcgen::CertificateParams::default();
        params.is_ca = rcgen::IsCa::Ca(rcgen::BasicConstraints::Unconstrained);
        params.self_signed(&key).unwrap().pem()
    }

    #[test]
    fn status_does_not_create_user_trust_files_or_databases() {
        let fixture = Fixture::new();
        let status = fixture.trust.status(&fixture.certificate).unwrap();
        assert!(status.supported);
        assert!(!status.authority_configured);
        assert!(!status.nss_trusted);
        assert!(!status.system_trusted);
        assert!(!fixture.trust.argv.exists());
        assert!(!fixture.trust.argv_journal.parent().unwrap().exists());
        assert!(!fixture.trust.nss_database.exists());
    }

    #[test]
    fn jsonc_ca_is_flat_preserves_comments_and_restores_original_bytes() {
        let fixture = Fixture::new();
        let original = "{\r\n  // keep me\r\n  \"certificate-authority\": \"/company/root.crt\",\r\n  \"disable-hardware-acceleration\": true,\r\n}\r\n";
        fixture.argv(original);
        let status = fixture.trust.install(&fixture.certificate, true).unwrap();
        assert!(status.authority_configured);
        assert!(!status.nss_trusted);
        let applied = fs::read_to_string(&fixture.trust.argv).unwrap();
        assert!(applied.contains("// keep me"));
        assert_eq!(
            lookup(&parse_argv(&applied).unwrap()),
            Some(Value::String(
                fixture
                    .certificate
                    .canonicalize()
                    .unwrap()
                    .to_str()
                    .unwrap()
                    .into()
            ))
        );
        fixture.trust.install(&fixture.certificate, false).unwrap();
        fixture.trust.remove(&fixture.certificate).unwrap();
        assert_eq!(fs::read_to_string(&fixture.trust.argv).unwrap(), original);
    }

    #[test]
    fn an_interrupted_first_apply_can_be_retried_without_losing_the_original() {
        let fixture = Fixture::new();
        let original = "{\"editor\": 1}";
        fixture.argv(original);
        let certificate = fixture.certificate.canonicalize().unwrap();
        let authority = certificate.to_str().unwrap().to_string();
        let root = parse_argv(original).unwrap();
        set_authority(&root, Some(&Value::String(authority.clone()))).unwrap();
        let record = ArgvJournal {
            path: fixture.trust.argv.clone(),
            original: Some(original.into()),
            before: None,
            applied_text: root.to_string(),
            authority,
            restore_whole: true,
        };
        write_atomic(
            &fixture.trust.argv_journal,
            &serde_json::to_vec(&record).unwrap(),
            0o600,
        )
        .unwrap();
        fixture.trust.install(&fixture.certificate, false).unwrap();
        fixture.trust.remove(&fixture.certificate).unwrap();
        assert_eq!(fs::read_to_string(&fixture.trust.argv).unwrap(), original);
    }

    #[test]
    fn restore_preserves_user_edits_and_authority_changes() {
        let fixture = Fixture::new();
        fixture.argv("{\"editor\": 1}");
        fixture.trust.install(&fixture.certificate, false).unwrap();
        let edited = fs::read_to_string(&fixture.trust.argv)
            .unwrap()
            .replace("\"editor\": 1", "\"editor\": 2");
        fixture.argv(&edited);
        // Reapply still owns only the CA argument, not the newer editor value.
        fixture.trust.install(&fixture.certificate, false).unwrap();
        fixture.trust.remove(&fixture.certificate).unwrap();
        let restored = parse_argv(&fs::read_to_string(&fixture.trust.argv).unwrap()).unwrap();
        assert!(lookup(&restored).is_none());
        assert_eq!(restored.to_serde_value().unwrap()["editor"], 2);

        fixture.trust.install(&fixture.certificate, false).unwrap();
        fixture.argv("{\"certificate-authority\": \"/new/user/ca\", \"editor\": 3}");
        assert!(fixture.trust.install(&fixture.certificate, false).is_err());
        fixture.trust.remove(&fixture.certificate).unwrap();
        assert!(fs::read_to_string(&fixture.trust.argv)
            .unwrap()
            .contains("/new/user/ca"));
    }

    #[test]
    fn created_argv_is_removed_and_invalid_or_duplicate_jsonc_is_untouched() {
        let fixture = Fixture::new();
        fixture.trust.install(&fixture.certificate, false).unwrap();
        fixture.trust.remove(&fixture.certificate).unwrap();
        assert!(!fixture.trust.argv.exists());
        for text in [
            "[]",
            "{broken",
            "{\"certificate-authority\":\"a\",\"certificate-authority\":\"b\"}",
        ] {
            fixture.argv(text);
            assert!(fixture.trust.install(&fixture.certificate, false).is_err());
            assert_eq!(fs::read_to_string(&fixture.trust.argv).unwrap(), text);
            assert!(!fixture.trust.argv_journal.exists());
        }
    }

    #[test]
    fn trust_reads_certificate_contents_instead_of_paths_or_receipts() {
        let fixture = Fixture::new();
        fixture.trust.install(&fixture.certificate, false).unwrap();
        assert!(
            fixture
                .trust
                .status(&fixture.certificate)
                .unwrap()
                .authority_configured
        );
        let second = fixture._dir.path().join("other.crt");
        fs::write(&second, ca_pem()).unwrap();
        let expected = certificate_der(&fs::read(&fixture.certificate).unwrap()).unwrap();
        fixture.argv(&format!(
            "{{\"certificate-authority\":{}}}",
            serde_json::to_string(&second).unwrap()
        ));
        assert!(!authority_matches(&fixture.trust.argv, &expected).unwrap());
        fs::write(&second, fs::read(&fixture.certificate).unwrap()).unwrap();
        assert!(authority_matches(&fixture.trust.argv, &expected).unwrap());
        fs::remove_file(&second).unwrap();
        assert!(
            !fixture
                .trust
                .status(&fixture.certificate)
                .unwrap()
                .authority_configured
        );
        fs::write(
            &fixture.trust.system_bundles[0],
            fs::read(&fixture.certificate).unwrap(),
        )
        .unwrap();
        assert!(
            fixture
                .trust
                .status(&fixture.certificate)
                .unwrap()
                .system_trusted
        );
    }

    #[test]
    fn nss_requires_ssl_ca_trust_and_exact_nickname() {
        let der = certificate_der(ca_pem().as_bytes()).unwrap();
        let nickname = nss_nickname(&der);
        assert_eq!(
            nss_trust_flags(&format!("{nickname}       C,,\n"), &nickname),
            Some("C,,")
        );
        assert!(ssl_ca_trusted("CT,C,C"));
        assert!(!ssl_ca_trusted(",C,C"));
        assert!(!ssl_ca_trusted("c,,"));
        assert!(nss_trust_flags(&format!("{nickname}foreign C,,"), &nickname).is_none());
        assert_ne!(
            nss_nickname(&certificate_der(ca_pem().as_bytes()).unwrap()),
            nickname
        );
    }

    #[cfg(unix)]
    #[test]
    fn nss_checks_exported_bytes_and_removes_only_unchanged_owned_entries() {
        use std::os::unix::fs::PermissionsExt;
        let mut fixture = Fixture::new();
        let database = &fixture.trust.nss_database;
        fs::create_dir_all(database).unwrap();
        fs::write(database.join("cert9.db"), "fixture database").unwrap();
        let fake = fixture._dir.path().join("fixture-certutil");
        fs::write(
            &fake,
            r#"#!/bin/sh
database=${2#sql:}
shift 2
case "$1" in
  -L)
    if [ "$2" = "-n" ]; then
      [ -f "$database/exported.pem" ] || exit 1
      /bin/cat "$database/exported.pem"
    else
      /bin/cat "$database/listing"
    fi
    ;;
  -D)
    : > "$database/deleted"
    : > "$database/listing"
    /bin/rm "$database/exported.pem"
    ;;
  *) exit 1 ;;
esac
"#,
        )
        .unwrap();
        fs::set_permissions(&fake, fs::Permissions::from_mode(0o700)).unwrap();
        fixture.trust.certutil = Some(fake);
        let cert = fs::read(&fixture.certificate).unwrap();
        let der = certificate_der(&cert).unwrap();
        let nickname = nss_nickname(&der);
        let listing = database.join("listing");
        let exported = database.join("exported.pem");
        fs::write(&listing, format!("{nickname}       C,,\n")).unwrap();
        fs::write(&exported, &cert).unwrap();
        assert!(
            fixture
                .trust
                .status(&fixture.certificate)
                .unwrap()
                .nss_trusted
        );
        fs::write(&listing, format!("{nickname}       ,C,C\n")).unwrap();
        assert!(
            !fixture
                .trust
                .status(&fixture.certificate)
                .unwrap()
                .nss_trusted
        );
        fs::write(&listing, format!("{nickname}       C,,\n")).unwrap();
        fs::write(&exported, ca_pem()).unwrap();
        assert!(
            !fixture
                .trust
                .status(&fixture.certificate)
                .unwrap()
                .nss_trusted
        );
        let receipt = NssReceipt {
            nickname,
            sha256: hex::encode(Sha256::digest(&der)),
        };
        write_atomic(
            &fixture.trust.nss_receipt,
            &serde_json::to_vec(&receipt).unwrap(),
            0o600,
        )
        .unwrap();
        fixture.trust.remove_nss().unwrap();
        assert!(exported.exists());
        assert!(!database.join("deleted").exists());
        fs::write(&exported, cert).unwrap();
        write_atomic(
            &fixture.trust.nss_receipt,
            &serde_json::to_vec(&receipt).unwrap(),
            0o600,
        )
        .unwrap();
        fixture.trust.remove_nss().unwrap();
        assert!(database.join("deleted").exists());
        assert!(!exported.exists());
        assert!(!fixture.trust.nss_receipt.exists());
    }

    #[cfg(unix)]
    #[test]
    fn symlink_argv_is_not_replaced_or_followed() {
        let fixture = Fixture::new();
        let target = fixture._dir.path().join("foreign.json");
        fs::write(&target, "{}").unwrap();
        fs::create_dir_all(fixture.trust.argv.parent().unwrap()).unwrap();
        std::os::unix::fs::symlink(&target, &fixture.trust.argv).unwrap();
        assert!(fixture.trust.install(&fixture.certificate, false).is_err());
        assert_eq!(fs::read_to_string(target).unwrap(), "{}");
        assert!(fs::symlink_metadata(&fixture.trust.argv)
            .unwrap()
            .file_type()
            .is_symlink());
    }
}
