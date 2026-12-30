//! Native registration only. The signing seed is independent from Noise keys.
use ed25519_dalek::{Signer, SigningKey};
use sha2::{Digest, Sha256};

pub fn register(seed: &[u8; 32], salt: &[u8; 32], challenge: &[u8; 32]) -> (String, Vec<u8>) {
    let key = SigningKey::from_bytes(seed);
    let public = key.verifying_key().to_bytes();
    let id = digest(&public, salt);
    let signed = [b"crbyok/register/v1".as_slice(), challenge, &id].concat();
    let signature = key.sign(&signed);
    (
        hex::encode(id),
        [public.as_slice(), salt, &signature.to_bytes()].concat(),
    )
}

fn digest(public: &[u8; 32], salt: &[u8; 32]) -> [u8; 32] {
    Sha256::new()
        .chain_update(b"crbyok/route/v1")
        .chain_update(public)
        .chain_update(salt)
        .finalize()
        .into()
}
pub fn address(seed: &[u8; 32], salt: &[u8; 32]) -> String {
    hex::encode(digest(
        &SigningKey::from_bytes(seed).verifying_key().to_bytes(),
        salt,
    ))
}

pub fn commitment(id: &[u8; 16], route: &str) -> [u8; 32] {
    Sha256::new()
        .chain_update(b"crbyok/route/accept/v1")
        .chain_update(id)
        .chain_update(route.as_bytes())
        .finalize()
        .into()
}
