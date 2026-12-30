//! A desktop can authorize only its own binding. The one-time decision also
//! covers the live generation and expiry; reconnects use the durable grant.
use crate::device::{Device, Role};
use ed25519_dalek::{Signer, SigningKey};
use sha2::{Digest, Sha256};

#[derive(Clone, Copy)]
pub struct Grant {
    pub desktop: Device,
    pub browser: Device,
    pub id: [u8; 16],
}
#[derive(Clone, Copy)]
pub struct Attempt {
    pub grant: Grant,
    pub nonce: [u8; 32],
    pub generation: u64,
    pub policy: u64,
    pub expires_ms: u64,
}
impl Grant {
    pub fn valid(&self) -> bool {
        self.desktop.role == Role::Desktop
            && self.browser.role == Role::Browser
            && self.desktop.trust == self.browser.trust
            && self.desktop.valid()
            && self.browser.valid()
            && self.browser.signing != self.desktop.signing
            && self.browser.noise != self.desktop.noise
    }
    fn statement(&self) -> Vec<u8> {
        [
            b"CRBYOK/desktop-approval/v1\0".as_slice(),
            &self.commitment(),
        ]
        .concat()
    }
    pub fn sign(&self, seed: &[u8; 32]) -> Option<[u8; 64]> {
        let key = SigningKey::from_bytes(seed);
        (self.valid() && key.verifying_key().to_bytes() == self.desktop.signing)
            .then(|| key.sign(&self.statement()).to_bytes())
    }
    pub fn commitment(&self) -> [u8; 32] {
        Sha256::new()
            .chain_update(b"CRBYOK/browser-grant/v1\0")
            .chain_update(self.id)
            .chain_update(self.desktop.trust.root)
            .chain_update(self.desktop.statement())
            .chain_update(self.browser.statement())
            .finalize()
            .into()
    }
    pub fn verify(&self, signature: &[u8]) -> bool {
        self.valid() && crate::device::verify(&self.desktop.signing, &self.statement(), signature)
    }
}
impl Attempt {
    pub fn commitment(&self, approve: bool) -> [u8; 32] {
        Sha256::new()
            .chain_update(b"CRBYOK/browser-decision/v1\0")
            .chain_update(self.grant.commitment())
            .chain_update(self.nonce)
            .chain_update(self.generation.to_be_bytes())
            .chain_update(self.policy.to_be_bytes())
            .chain_update(self.expires_ms.to_be_bytes())
            .chain_update([approve as u8])
            .finalize()
            .into()
    }
    fn statement(&self, approve: bool) -> Vec<u8> {
        [
            b"CRBYOK/desktop-decision/v1\0".as_slice(),
            &self.commitment(approve),
        ]
        .concat()
    }
    pub fn decide(&self, seed: &[u8; 32], approve: bool) -> Option<[u8; 64]> {
        let key = SigningKey::from_bytes(seed);
        (self.grant.valid() && key.verifying_key().to_bytes() == self.grant.desktop.signing)
            .then(|| key.sign(&self.statement(approve)).to_bytes())
    }
    pub fn code(&self) -> String {
        let digest = self.commitment(true);
        let n = u32::from_be_bytes(digest[..4].try_into().unwrap()) % 1_000_000;
        format!("{n:06}")
    }
    pub fn verify(&self, approve: bool, signature: &[u8]) -> bool {
        self.grant.valid()
            && crate::device::verify(
                &self.grant.desktop.signing,
                &self.statement(approve),
                signature,
            )
    }
}
