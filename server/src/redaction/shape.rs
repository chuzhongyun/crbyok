//! Format-preserving fake keys ("保留密钥格式" / Shape mode).
//!
//! Replaces eligible secret keys with deterministic synthetic keys preserving
//! prefix, length, separators, and per-character class (`A-Z`, `a-z`, `0-9`),
//! so tools and models do not break on key-format validation while upstream
//! never sees the real secret.
use aws_lc_rs::hmac;

const MIN_SHAPE_LEN: usize = 8;
const MIN_RANDOM_CHARS: usize = 6;

const KEY_PREFIXES: &[&str] = &[
    "sk-ant-api03-",
    "sk-ant-oat01-",
    "sk-ant-admin01-",
    "sk-proj-",
    "sk-svcacct-",
    "sk-or-v1-",
    "github_pat_",
    "sk-live-",
    "sk-test-",
    "sk_live_",
    "sk_test_",
    "rk_live_",
    "rk_test_",
    "pk_live_",
    "pk_test_",
    "dop_v1_",
];

/// Returns the structural prefix of `value` that identifies its key kind.
pub(super) fn key_head(value: &str) -> &str {
    for prefix in KEY_PREFIXES {
        if value.starts_with(prefix) {
            return prefix;
        }
    }
    if value.starts_with("AKIA") || value.starts_with("ASIA") {
        return &value[..4];
    }
    let bytes = value.as_bytes();
    for i in 0..bytes.len().min(6) {
        let b = bytes[i];
        if (b == b'-' || b == b'_') && i > 0 {
            return &value[..=i];
        }
        if !b.is_ascii_alphabetic() {
            break;
        }
    }
    ""
}

/// Safe hint for audit display: key prefix if present, else first character.
pub(super) fn audit_head(value: &str, is_secret: bool) -> String {
    if is_secret {
        let head = key_head(value);
        if !head.is_empty() {
            return head.to_owned();
        }
    }
    value
        .chars()
        .next()
        .map(|c| c.to_string())
        .unwrap_or_default()
}

/// Generates a deterministic format-preserving fake key if `value` is eligible.
/// Returns `None` for PEM blocks, values with spaces/quotes, or values too short.
pub(super) fn make_shaped_key(hmac_key: &hmac::Key, value: &str) -> Option<String> {
    if value.len() < MIN_SHAPE_LEN {
        return None;
    }
    if !value
        .bytes()
        .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.'))
    {
        return None;
    }

    let head = key_head(value);
    let tail = &value[head.len()..];
    let randomizable = tail.bytes().filter(|b| b.is_ascii_alphanumeric()).count();
    if randomizable < MIN_RANDOM_CHARS {
        return None;
    }

    let mut out = String::with_capacity(value.len());
    out.push_str(head);

    let mut stream = HmacByteStream::new(hmac_key, value.as_bytes());
    for byte in tail.bytes() {
        let mapped = match byte {
            b'A'..=b'Z' => b'A' + (stream.next_byte() % 26),
            b'a'..=b'z' => b'a' + (stream.next_byte() % 26),
            b'0'..=b'9' => b'0' + (stream.next_byte() % 10),
            other => other,
        };
        out.push(mapped as char);
    }

    // Guarantee we never accidentally output the original secret.
    if out == value {
        return None;
    }
    Some(out)
}

struct HmacByteStream<'a> {
    key: &'a hmac::Key,
    seed: &'a [u8],
    counter: u32,
    block: [u8; 32],
    offset: usize,
}

impl<'a> HmacByteStream<'a> {
    fn new(key: &'a hmac::Key, seed: &'a [u8]) -> Self {
        Self {
            key,
            seed,
            counter: 0,
            block: [0u8; 32],
            offset: 32,
        }
    }

    fn next_byte(&mut self) -> u8 {
        if self.offset >= self.block.len() {
            let mut ctx = hmac::Context::with_key(self.key);
            ctx.update(b"crbyok-shape:");
            ctx.update(&self.counter.to_le_bytes());
            ctx.update(b":");
            ctx.update(self.seed);
            let tag = ctx.sign();
            self.block.copy_from_slice(tag.as_ref());
            self.counter = self.counter.wrapping_add(1);
            self.offset = 0;
        }
        let b = self.block[self.offset];
        self.offset += 1;
        b
    }
}
