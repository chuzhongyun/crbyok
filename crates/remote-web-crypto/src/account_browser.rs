//! Typed browser bindings for offline trust and device verification.
use crate::device::{public, Device, Recovery, Role, Trust};
use wasm_bindgen::prelude::*;
use zeroize::Zeroizing;

fn rejected() -> JsValue {
    JsValue::from_str("Invalid Web device identity")
}
fn fixed<const N: usize>(v: &[u8]) -> Result<[u8; N], JsValue> {
    v.try_into().map_err(|_| rejected())
}

#[wasm_bindgen]
pub struct AccountDevice(Device);

#[wasm_bindgen]
impl AccountDevice {
    #[wasm_bindgen(constructor)]
    pub fn new(
        account: &[u8],
        epoch: u64,
        root: &[u8],
        desktop: bool,
        id: &[u8],
        noise: &[u8],
        signing: &[u8],
    ) -> Result<Self, JsValue> {
        Ok(Self(Device {
            trust: Trust {
                account: fixed(account)?,
                epoch,
                root: fixed(root)?,
            },
            role: if desktop {
                Role::Desktop
            } else {
                Role::Browser
            },
            id: fixed(id)?,
            noise: fixed(noise)?,
            signing: fixed(signing)?,
        }))
    }
    pub fn verify_grant(
        &self,
        desktop: &AccountDevice,
        id: &[u8],
        proof: &[u8],
    ) -> Result<bool, JsValue> {
        Ok(crate::browser_grant::Grant {
            desktop: desktop.0,
            browser: self.0,
            id: fixed(id)?,
        }
        .verify(proof))
    }
    pub fn attempt(
        &self,
        desktop: &AccountDevice,
        id: &[u8],
        nonce: &[u8],
        generation: u64,
        policy: u64,
        expires_ms: u64,
    ) -> Result<BrowserAttempt, JsValue> {
        let grant = crate::browser_grant::Grant {
            desktop: desktop.0,
            browser: self.0,
            id: fixed(id)?,
        };
        if !grant.valid() {
            return Err(rejected());
        }
        Ok(BrowserAttempt(crate::browser_grant::Attempt {
            grant,
            nonce: fixed(nonce)?,
            generation,
            policy,
            expires_ms,
        }))
    }
    pub fn verify(&self, proof: &[u8]) -> bool {
        self.0.verify(proof)
    }
    pub fn verify_response(&self, nonce: &[u8], proof: &[u8]) -> bool {
        fixed(nonce).is_ok_and(|n| self.0.verify_response(&n, proof))
    }
    pub fn data_prologue(
        &self,
        desktop: &AccountDevice,
        connection: &[u8],
        policy: u64,
        attempt: &[u8],
        grant: &[u8],
    ) -> Result<Vec<u8>, JsValue> {
        self.0
            .data_prologue(
                &desktop.0,
                &fixed(connection)?,
                policy,
                &fixed(attempt)?,
                &fixed(grant)?,
            )
            .ok_or_else(rejected)
    }
    pub fn prologue(
        &self,
        desktop: &AccountDevice,
        connection: &[u8],
        policy: u64,
    ) -> Result<Vec<u8>, JsValue> {
        self.0
            .prologue(&desktop.0, &fixed(connection)?, policy)
            .ok_or_else(rejected)
    }
    pub fn register_browser(
        &self,
        file: Vec<u8>,
        private: Vec<u8>,
        seed: Vec<u8>,
    ) -> Result<Vec<u8>, JsValue> {
        let (file, private, seed) = (
            Zeroizing::new(file),
            Zeroizing::new(private),
            Zeroizing::new(seed),
        );
        let secret: &[u8; 32] = seed.as_slice().try_into().map_err(|_| rejected())?;
        let noise =
            curve25519_dalek::montgomery::MontgomeryPoint::mul_base_clamped(fixed(&private)?);
        if self.0.role != Role::Browser
            || self.0.signing != public(secret)
            || self.0.noise != noise.to_bytes()
        {
            return Err(rejected());
        }
        let kit = Recovery::import(&file, self.0.trust).ok_or_else(rejected)?;
        Ok(kit.sign(&self.0).ok_or_else(rejected)?.to_vec())
    }
    pub fn respond(&self, seed: Vec<u8>, nonce: &[u8]) -> Result<Vec<u8>, JsValue> {
        let seed = Zeroizing::new(seed);
        let secret = seed.as_slice().try_into().map_err(|_| rejected())?;
        Ok(self
            .0
            .respond(secret, &fixed(nonce)?)
            .ok_or_else(rejected)?
            .to_vec())
    }
}
#[wasm_bindgen]
pub fn signing_public(seed: Vec<u8>) -> Result<Vec<u8>, JsValue> {
    let seed = Zeroizing::new(seed);
    Ok(public(seed.as_slice().try_into().map_err(|_| rejected())?).to_vec())
}

#[wasm_bindgen]
pub struct BrowserAttempt(crate::browser_grant::Attempt);
#[wasm_bindgen]
impl BrowserAttempt {
    pub fn code(&self) -> String {
        self.0.code()
    }
    pub fn commitment(&self) -> Vec<u8> {
        self.0.commitment(true).to_vec()
    }
    pub fn verify(&self, approved: bool, decision: &[u8]) -> bool {
        self.0.verify(approved, decision)
    }
}
