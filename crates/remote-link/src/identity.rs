//! Long-lived Ed25519 device identity, fingerprints, and 4×3 MITM safety codes.
use base64::{engine::general_purpose::URL_SAFE_NO_PAD, Engine};
use iroh::{PublicKey, SecretKey};
use sha2::{Digest, Sha256};

use crate::{LinkError, Result};

const SAFETY_CODE_DOMAIN: &[u8] = b"crbyok-link-safety-v1";

#[derive(Clone)]
pub struct DeviceIdentity {
    secret: SecretKey,
}

impl std::fmt::Debug for DeviceIdentity {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("DeviceIdentity")
            .field("device_id", &self.device_id())
            .finish_non_exhaustive()
    }
}

impl DeviceIdentity {
    pub fn generate() -> Self {
        let mut bytes = [0u8; 32];
        fill_random(&mut bytes);
        Self {
            secret: SecretKey::from_bytes(&bytes),
        }
    }

    pub fn from_secret_hex(encoded: &str) -> Result<Self> {
        let raw = hex::decode(encoded.trim())
            .map_err(|error| LinkError::Identity(format!("invalid secret hex: {error}")))?;
        let bytes: [u8; 32] = raw
            .try_into()
            .map_err(|_| LinkError::Identity("Ed25519 secret key must be 32 bytes".into()))?;
        Ok(Self {
            secret: SecretKey::from_bytes(&bytes),
        })
    }

    pub fn secret_hex(&self) -> String {
        hex::encode(self.secret.to_bytes())
    }

    pub fn secret_key(&self) -> SecretKey {
        self.secret.clone()
    }

    pub fn public_key(&self) -> PublicKey {
        self.secret.public()
    }

    pub fn public_bytes(&self) -> [u8; 32] {
        *self.secret.public().as_bytes()
    }

    /// Canonical 64-char hex Endpoint ID.
    pub fn device_id(&self) -> String {
        hex::encode(self.public_bytes())
    }

    /// Compact base64url public key used in QR codes and mDNS TXT records.
    pub fn public_b64url(&self) -> String {
        URL_SAFE_NO_PAD.encode(self.public_bytes())
    }

    pub fn fingerprint(&self) -> String {
        format_fingerprint(&self.public_bytes())
    }
}

pub fn parse_public_key_hex(device_id: &str) -> Result<PublicKey> {
    let raw = hex::decode(device_id.trim())
        .map_err(|error| LinkError::Identity(format!("invalid device id hex: {error}")))?;
    let bytes: [u8; 32] = raw
        .try_into()
        .map_err(|_| LinkError::Identity("device id must be 32 bytes".into()))?;
    PublicKey::from_bytes(&bytes)
        .map_err(|error| LinkError::Identity(format!("invalid Ed25519 public key: {error}")))
}

pub fn parse_public_key_b64url(encoded: &str) -> Result<PublicKey> {
    let raw = URL_SAFE_NO_PAD
        .decode(encoded.trim())
        .map_err(|error| LinkError::Identity(format!("invalid public key base64url: {error}")))?;
    let bytes: [u8; 32] = raw
        .try_into()
        .map_err(|_| LinkError::Identity("Ed25519 public key must be 32 bytes".into()))?;
    PublicKey::from_bytes(&bytes)
        .map_err(|error| LinkError::Identity(format!("invalid Ed25519 public key: {error}")))
}

/// Formats SHA-256(pubkey)[..16] into 4-hex-digit groups for human verification.
pub fn format_fingerprint(public_key: &[u8; 32]) -> String {
    let digest = Sha256::digest(public_key);
    let hex_str = hex::encode(&digest[..16]);
    hex_str
        .as_bytes()
        .chunks(4)
        .map(|chunk| std::str::from_utf8(chunk).unwrap_or_default())
        .collect::<Vec<_>>()
        .join(" ")
}

/// Computes the 4×3-digit MITM safety code shared by desktop and phone during pairing:
/// `SHA256("crbyok-link-safety-v1" || desktop_pk || phone_pk)[..12]`, each 3-byte
/// big-endian integer mod 1000.
pub fn compute_safety_code(desktop_pubkey: &[u8; 32], phone_pubkey: &[u8; 32]) -> String {
    let mut hasher = Sha256::new();
    hasher.update(SAFETY_CODE_DOMAIN);
    hasher.update(desktop_pubkey);
    hasher.update(phone_pubkey);
    let digest = hasher.finalize();

    let mut groups = Vec::with_capacity(4);
    for chunk in digest[..12].as_chunks::<3>().0 {
        let value = u32::from_be_bytes([0, chunk[0], chunk[1], chunk[2]]) % 1000;
        groups.push(format!("{value:03}"));
    }
    groups.join(" ")
}

pub(crate) fn fill_random(dest: &mut [u8]) {
    let mut generated = 0usize;
    while generated < dest.len() {
        let key = SecretKey::generate();
        let bytes = key.to_bytes();
        let take = (dest.len() - generated).min(bytes.len());
        dest[generated..generated + take].copy_from_slice(&bytes[..take]);
        generated += take;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn identity_round_trip_and_safety_code_are_deterministic() {
        let desktop = DeviceIdentity::generate();
        let restored = DeviceIdentity::from_secret_hex(&desktop.secret_hex()).unwrap();
        assert_eq!(desktop.device_id(), restored.device_id());
        assert_eq!(
            parse_public_key_b64url(&desktop.public_b64url()).unwrap(),
            desktop.public_key()
        );

        let phone = DeviceIdentity::generate();
        let code_a = compute_safety_code(&desktop.public_bytes(), &phone.public_bytes());
        let code_b = compute_safety_code(&desktop.public_bytes(), &phone.public_bytes());
        let swapped = compute_safety_code(&phone.public_bytes(), &desktop.public_bytes());
        assert_eq!(code_a, code_b);
        assert_eq!(code_a.len(), 15); // "123 456 789 012"
        assert_ne!(code_a, swapped);
    }
}
