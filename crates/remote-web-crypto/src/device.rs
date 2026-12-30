//! Account device certificates. All fields have fixed wire sizes. The verifier
//! constructs the expected claims locally, never from the signature itself.
use ed25519_dalek::{Signature, Signer, SigningKey, VerifyingKey};
use zeroize::Zeroizing;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
#[repr(u8)]
pub enum Role {
    Browser = 1,
    Desktop = 2,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Trust {
    pub account: [u8; 16],
    pub epoch: u64,
    pub root: [u8; 32],
}
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Device {
    pub trust: Trust,
    pub role: Role,
    /// Binding ID for a desktop, registration ID for a browser.
    pub id: [u8; 16],
    pub noise: [u8; 32],
    pub signing: [u8; 32],
}
const KIT: &[u8] = b"CRBYOK/account-recovery/v1\0";
pub struct Recovery(SigningKey, Trust);
impl Recovery {
    pub fn create(account: [u8; 16], epoch: u64, seed: &[u8; 32]) -> Self {
        let key = SigningKey::from_bytes(seed);
        let root = key.verifying_key().to_bytes();
        Self(
            key,
            Trust {
                account,
                epoch,
                root,
            },
        )
    }
    pub fn trust(&self) -> Trust {
        self.1
    }
    pub fn export(&self) -> Zeroizing<Vec<u8>> {
        Zeroizing::new(
            [
                KIT,
                &self.1.account,
                &self.1.epoch.to_be_bytes(),
                self.0.as_bytes(),
                &self.1.root,
            ]
            .concat(),
        )
    }
    pub fn import(bytes: &[u8], expected: Trust) -> Option<Self> {
        let data = bytes.strip_prefix(KIT)?;
        if data.len() != 88
            || data[..16] != expected.account
            || data[16..24] != expected.epoch.to_be_bytes()
            || data[56..] != expected.root
        {
            return None;
        }
        let kit = Self::create(
            expected.account,
            expected.epoch,
            data[24..56].try_into().ok()?,
        );
        (kit.1 == expected).then_some(kit)
    }
    pub fn sign(&self, device: &Device) -> Option<[u8; 64]> {
        if device.trust != self.1 || !device.valid() {
            return None;
        }
        Some(self.0.sign(&device.statement()).to_bytes())
    }
}
impl Device {
    pub(crate) fn valid(&self) -> bool {
        self.trust.epoch > 0
            && self.noise != [0; 32]
            && self.signing != self.trust.root
            && VerifyingKey::from_bytes(&self.signing).is_ok_and(|k| !k.is_weak())
    }
    pub(crate) fn statement(&self) -> Vec<u8> {
        [
            b"CRBYOK/device/v1\0".as_slice(),
            &self.trust.account,
            &self.trust.epoch.to_be_bytes(),
            &[self.role as u8],
            &self.id,
            &self.noise,
            &self.signing,
        ]
        .concat()
    }
    pub fn verify(&self, proof: &[u8]) -> bool {
        self.valid() && verify(&self.trust.root, &self.statement(), proof)
    }
    fn challenge(&self, nonce: &[u8; 32]) -> Vec<u8> {
        [
            b"CRBYOK/possession/v1\0".as_slice(),
            &self.statement(),
            nonce,
        ]
        .concat()
    }
    pub fn respond(&self, seed: &[u8; 32], nonce: &[u8; 32]) -> Option<[u8; 64]> {
        let key = SigningKey::from_bytes(seed);
        (self.signing == key.verifying_key().to_bytes())
            .then(|| key.sign(&self.challenge(nonce)).to_bytes())
    }
    pub fn verify_response(&self, nonce: &[u8; 32], response: &[u8]) -> bool {
        verify(&self.signing, &self.challenge(nonce), response)
    }
    /// Include both complete identities in the Noise prologue.
    /// A separate Noise session with an explicit purpose and the connection's
    /// single-use attempt. The zero UUID is reserved for account-wide grants.
    pub fn data_prologue(
        &self,
        desktop: &Self,
        connection: &[u8; 16],
        policy: u64,
        attempt: &[u8; 16],
        grant: &[u8; 16],
    ) -> Option<Vec<u8>> {
        if attempt == &[0; 16] {
            return None;
        }
        let mut bytes = self.prologue(desktop, connection, policy)?;
        bytes.extend_from_slice(b"CRBYOK/rtc-data/v1\0");
        bytes.extend_from_slice(attempt);
        bytes.extend_from_slice(grant);
        Some(bytes)
    }
    pub fn prologue(&self, desktop: &Self, connection: &[u8; 16], policy: u64) -> Option<Vec<u8>> {
        if self.role != Role::Browser
            || desktop.role != Role::Desktop
            || self.trust != desktop.trust
            || policy == 0
        {
            return None;
        }
        Some(
            [
                b"CRBYOK/session/v1\0".as_slice(),
                connection,
                &policy.to_be_bytes(),
                &self.statement(),
                &desktop.statement(),
            ]
            .concat(),
        )
    }
}
pub(crate) fn verify(key: &[u8; 32], message: &[u8], proof: &[u8]) -> bool {
    let (Ok(key), Ok(sig)) = (VerifyingKey::from_bytes(key), Signature::from_slice(proof)) else {
        return false;
    };
    key.verify_strict(message, &sig).is_ok()
}
pub fn public(seed: &[u8; 32]) -> [u8; 32] {
    SigningKey::from_bytes(seed).verifying_key().to_bytes()
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn recovery_is_offline_and_account_scoped() {
        let kit = Recovery::create([1; 16], 1, &[2; 32]);
        let file = kit.export();
        assert!(Recovery::import(&file, kit.trust()).is_some());
        assert!(Recovery::import(
            &file,
            Trust {
                epoch: 2,
                ..kit.trust()
            }
        )
        .is_none());
        for i in 0..file.len() {
            let mut changed = file.clone();
            changed[i] ^= 1;
            assert!(Recovery::import(&changed, kit.trust()).is_none())
        }
    }
    #[test]
    fn two_browsers_two_desktops() {
        use crate::{generate_keypair, Handshake};
        let root = Recovery::create([1; 16], 1, &[2; 32]);
        let kit = Recovery::import(&root.export(), root.trust()).unwrap();
        let peers = [3, 4, 5, 6].map(|v| {
            let (sk, pk) = generate_keypair().unwrap();
            let d = Device {
                trust: root.trust(),
                role: if v < 5 { Role::Browser } else { Role::Desktop },
                id: [v; 16],
                noise: pk.try_into().unwrap(),
                signing: public(&[v; 32]),
            };
            let proof = kit.sign(&d).unwrap();
            let response = d.respond(&[v; 32], &[7; 32]).unwrap();
            assert!(d.verify_response(&[7; 32], &response));
            assert!(!d.verify_response(&[8; 32], &response));
            assert!(!d.verify(&response));
            (d, sk, proof)
        });
        for (b, bs, bp) in &peers[..2] {
            for (d, ds, dp) in &peers[2..] {
                assert!(d.verify(dp) && b.verify(bp));
                let context = b.data_prologue(d, &[1; 16], 1, &[2; 16], &[0; 16]).unwrap();
                assert_ne!(Some(&context), b.prologue(d, &[1; 16], 1).as_ref());
                assert_ne!(
                    Some(&context),
                    b.data_prologue(d, &[1; 16], 1, &[3; 16], &[0; 16]).as_ref()
                );
                assert_ne!(
                    Some(&context),
                    b.data_prologue(d, &[1; 16], 1, &[2; 16], &[4; 16]).as_ref()
                );
                assert!(!d.verify(bp));
                for bad in [
                    Device {
                        role: Role::Browser,
                        ..*d
                    },
                    Device {
                        noise: b.noise,
                        ..*d
                    },
                    Device {
                        signing: b.signing,
                        ..*d
                    },
                    Device { id: b.id, ..*d },
                    Device {
                        trust: Trust {
                            account: [7; 16],
                            ..d.trust
                        },
                        ..*d
                    },
                    Device {
                        trust: Trust {
                            epoch: 2,
                            ..d.trust
                        },
                        ..*d
                    },
                ] {
                    assert!(!bad.verify(dp));
                }
                let p = b.prologue(d, &[9; 16], 1).unwrap();
                let mut a = Handshake::new(true, bs, &p).unwrap();
                let mut z = Handshake::new(false, ds, &p).unwrap();
                z.read(&a.write(&[]).unwrap()).unwrap();
                a.read(&z.write(&[]).unwrap()).unwrap();
                z.read(&a.write(&[]).unwrap()).unwrap();
                let mut x = a.finish(&d.noise).unwrap();
                let mut y = z.finish(&b.noise).unwrap();
                assert_eq!(y.read(&x.write(b"ok").unwrap()).unwrap(), b"ok");
            }
        }
    }
}
