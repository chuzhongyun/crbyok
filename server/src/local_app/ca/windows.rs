//! Implements Windows-specific certificate authority integration.
//! Native Windows system root-store access without external command-line tools.

use std::{
    ffi::c_void,
    io,
    path::{Path, PathBuf},
    process::Command,
    ptr, slice,
};

use windows_sys::Win32::Security::Cryptography::{
    CertCloseStore, CertEnumCertificatesInStore, CertOpenStore, CERT_STORE_OPEN_EXISTING_FLAG,
    CERT_STORE_PROV_SYSTEM_W, CERT_STORE_READONLY_FLAG, CERT_SYSTEM_STORE_CURRENT_USER,
    CERT_SYSTEM_STORE_LOCAL_MACHINE,
};

use crate::{Error, Result};

const ROOT_STORE: [u16; 5] = [b'R' as u16, b'O' as u16, b'O' as u16, b'T' as u16, 0];

pub(super) fn is_installed(cert: &str) -> Result<bool> {
    let der = certificate_der(cert)?;
    for location in [
        CERT_SYSTEM_STORE_CURRENT_USER,
        CERT_SYSTEM_STORE_LOCAL_MACHINE,
    ] {
        let Ok(store) = open_root_store(location) else {
            continue;
        };
        let found = store_contains_der(store, &der);
        let _ = close_store(store);
        if found {
            return Ok(true);
        }
    }
    Ok(false)
}

/// Resolves `certutil.exe` via `%SystemRoot%` / `%WINDIR%` absolute paths first
/// so restricted-PATH host environments do not fail with `Executable not found`.
pub(crate) fn resolve_certutil_from_roots(roots: &[PathBuf]) -> PathBuf {
    for root in roots {
        if root.as_os_str().is_empty() {
            continue;
        }
        for subdir in ["System32", "Sysnative"] {
            let candidate = root.join(subdir).join("certutil.exe");
            if candidate.is_file() {
                return candidate;
            }
        }
    }
    PathBuf::from("certutil.exe")
}

#[cfg(not(test))]
fn resolve_certutil() -> PathBuf {
    let mut roots = Vec::new();
    for var in ["SystemRoot", "SYSTEMROOT", "WINDIR", "windir"] {
        if let Some(value) = std::env::var_os(var) {
            let path = PathBuf::from(value);
            if !roots.contains(&path) {
                roots.push(path);
            }
        }
    }
    let default_root = PathBuf::from(r"C:\Windows");
    if !roots.contains(&default_root) {
        roots.push(default_root);
    }
    resolve_certutil_from_roots(&roots)
}

/// Installs the CA into the current user's Trusted Root store, triggering
/// Windows' native confirmation dialog without requiring UAC elevation.
#[cfg(not(test))]
pub(super) fn install_user_root(cert_path: &Path) -> Result<()> {
    use std::os::windows::process::CommandExt;
    const CREATE_NO_WINDOW: u32 = 0x0800_0000;
    let status = Command::new(resolve_certutil())
        .creation_flags(CREATE_NO_WINDOW)
        .args(["-user", "-addstore", "-f", "Root"])
        .arg(cert_path)
        .status()?;
    if status.success() {
        Ok(())
    } else {
        Err(Error::Config(
            "Windows CA trust confirmation was cancelled or failed".into(),
        ))
    }
}

fn store_contains_der(store: *mut c_void, der: &[u8]) -> bool {
    let mut context = ptr::null();
    let mut found = false;
    loop {
        context = unsafe { CertEnumCertificatesInStore(store, context) };
        if context.is_null() {
            break;
        }
        let encoded = unsafe {
            slice::from_raw_parts((*context).pbCertEncoded, (*context).cbCertEncoded as usize)
        };
        if encoded == der {
            found = true;
            break;
        }
    }
    if !context.is_null() {
        unsafe { windows_sys::Win32::Security::Cryptography::CertFreeCertificateContext(context) };
    }
    found
}

fn certificate_der(cert: &str) -> Result<Vec<u8>> {
    pem::parse(cert)
        .map(|pem| pem.into_contents())
        .map_err(|error| Error::Config(format!("parse CA PEM: {error}")))
}

fn open_root_store(location: u32) -> Result<*mut c_void> {
    let flags = location | CERT_STORE_OPEN_EXISTING_FLAG | CERT_STORE_READONLY_FLAG;
    let store = unsafe {
        CertOpenStore(
            CERT_STORE_PROV_SYSTEM_W,
            0,
            0,
            flags,
            ROOT_STORE.as_ptr().cast(),
        )
    };
    if store.is_null() {
        return Err(Error::Config(format!(
            "open Windows Root store: {}",
            io::Error::last_os_error()
        )));
    }
    Ok(store)
}

fn close_store(store: *mut c_void) -> Result<()> {
    if unsafe { CertCloseStore(store, 0) } == 0 {
        return Err(Error::Config(format!(
            "close Windows certificate store: {}",
            io::Error::last_os_error()
        )));
    }
    Ok(())
}
