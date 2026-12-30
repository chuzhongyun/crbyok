//! Compact QR pairing payloads, 16-byte one-time tokens, and constant-time verification.
use std::time::{SystemTime, UNIX_EPOCH};

use base64::{engine::general_purpose::URL_SAFE_NO_PAD, Engine};
use iroh::PublicKey;
use serde::{Deserialize, Serialize};
use subtle::ConstantTimeEq;

use crate::{
    identity::{fill_random, parse_public_key_b64url},
    LinkError, Result,
};

pub const PAIRING_URI_PREFIX: &str = "crbyok://pair?";
pub const PAIRING_TTL_SECS: i64 = 10 * 60;

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct PairingPayload {
    pub direct_only: bool,
    pub expires: i64,
    pub k: String,
    pub t: String,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub r: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub a: Vec<String>,
}

impl PairingPayload {
    /// Serializes to a compact query URI (~100–150 chars, QR Version 6–7) so phone cameras scan instantly.
    pub fn to_uri(&self) -> Result<String> {
        let mut out = format!(
            "{PAIRING_URI_PREFIX}k={}&t={}",
            self.k.trim(),
            self.t.trim()
        );
        out.push_str(&format!(
            "&v={}&x={}&d={}",
            crate::LINK_PROTOCOL_VERSION,
            self.expires,
            u8::from(self.direct_only)
        ));
        let addrs: Vec<&str> = self
            .a
            .iter()
            .map(|s| s.trim())
            .filter(|s| !s.is_empty())
            .take(2)
            .collect();
        if !addrs.is_empty() {
            out.push_str("&a=");
            out.push_str(&addrs.join(","));
        }
        if let Some(relay) = self.r.iter().map(|s| s.trim()).find(|s| !s.is_empty()) {
            let compact = relay
                .strip_prefix("https://")
                .unwrap_or(relay)
                .trim_end_matches('/');
            out.push_str("&r=");
            out.push_str(compact);
        }
        Ok(out)
    }

    pub fn from_uri(uri: &str) -> Result<Self> {
        let trimmed = uri.trim();
        let query = trimmed.strip_prefix(PAIRING_URI_PREFIX).ok_or_else(|| {
            LinkError::Pairing("pairing link must start with crbyok://pair?".into())
        })?;
        let (mut version, mut expires, mut direct) = (None, None, None);
        let mut k = String::new();
        let mut t = String::new();
        let mut r = Vec::new();
        let mut a = Vec::new();

        for part in query.split('&') {
            let Some((key, val)) = part.split_once('=') else {
                continue;
            };
            let val = val.trim();
            if val.is_empty() {
                continue;
            }
            match key {
                "v" => version = val.parse::<u32>().ok(),
                "x" => expires = val.parse::<i64>().ok(),
                "d" => {
                    direct = match val {
                        "1" => Some(true),
                        "0" => Some(false),
                        _ => None,
                    }
                }
                "k" => k = val.to_owned(),
                "t" => t = val.to_owned(),
                "a" => {
                    for addr in val.split(',').map(str::trim).filter(|s| !s.is_empty()) {
                        a.push(addr.to_owned());
                    }
                }
                "r" => {
                    for raw in val.split(',').map(str::trim).filter(|s| !s.is_empty()) {
                        if raw.contains("://") {
                            r.push(raw.to_owned());
                        } else {
                            r.push(format!("https://{raw}"));
                        }
                    }
                }
                _ => {}
            }
        }

        if k.is_empty() || t.is_empty() {
            return Err(LinkError::Pairing(
                "pairing link is missing desktop key or token".into(),
            ));
        }
        if version != Some(crate::LINK_PROTOCOL_VERSION) {
            return Err(LinkError::Pairing(
                "Update desktop and mobile to matching versions".into(),
            ));
        }
        let expires = expires
            .filter(|x| *x > now_unix_secs())
            .ok_or_else(|| LinkError::Pairing("Pairing code expired".into()))?;
        let direct_only =
            direct.ok_or_else(|| LinkError::Pairing("Missing relay policy".into()))?;
        let payload = Self {
            k,
            t,
            r,
            a,
            direct_only,
            expires,
        };
        let _ = payload.desktop_public_key()?;
        Ok(payload)
    }

    pub fn desktop_public_key(&self) -> Result<PublicKey> {
        parse_public_key_b64url(&self.k)
    }
}

#[derive(Clone, Debug)]
pub struct PairingToken {
    raw: [u8; 16],
    expires_at_secs: i64,
}

impl PairingToken {
    pub fn generate(ttl_secs: i64) -> Self {
        let mut raw = [0u8; 16];
        fill_random(&mut raw);
        Self {
            raw,
            expires_at_secs: now_unix_secs() + ttl_secs.max(1),
        }
    }

    pub fn encoded(&self) -> String {
        URL_SAFE_NO_PAD.encode(self.raw)
    }

    pub fn expires_at_secs(&self) -> i64 {
        self.expires_at_secs
    }

    pub fn is_expired(&self) -> bool {
        now_unix_secs() >= self.expires_at_secs
    }

    pub fn verify(&self, supplied: &str) -> bool {
        if self.is_expired() {
            return false;
        }
        let Ok(decoded) = URL_SAFE_NO_PAD.decode(supplied.trim()) else {
            return false;
        };
        if decoded.len() != self.raw.len() {
            return false;
        }
        bool::from(decoded.as_slice().ct_eq(&self.raw))
    }
}

pub fn now_unix_secs() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::identity::DeviceIdentity;

    #[test]
    fn pairing_uri_round_trip_and_token_verification() {
        let desktop = DeviceIdentity::generate();
        let token = PairingToken::generate(PAIRING_TTL_SECS);
        let payload = PairingPayload {
            direct_only: false,
            expires: token.expires_at_secs(),
            k: desktop.public_b64url(),
            t: token.encoded(),
            r: vec!["https://aps1-1.relay.n0.iroh-canary.iroh.link".into()],
            a: vec!["192.168.1.10:47200".into()],
        };
        let uri = payload.to_uri().unwrap();
        assert!(
            uri.len() <= 190,
            "pairing URI should stay compact for sparse QR codes, got {} chars: {uri}",
            uri.len()
        );
        let parsed = PairingPayload::from_uri(&uri).unwrap();
        assert_eq!(parsed, payload);
        assert!(PairingPayload::from_uri(&uri.replace("&v=2", "&v=1")).is_err());
        assert!(PairingPayload::from_uri(&format!("{uri}&x=1")).is_err());
        assert!(token.verify(&parsed.t));
        assert!(!token.verify("invalid-token"));
        assert_eq!(parsed.desktop_public_key().unwrap(), desktop.public_key());
    }
}
