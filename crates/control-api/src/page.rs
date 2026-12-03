//! Keyset pagination primitives.
use base64::{engine::general_purpose::URL_SAFE_NO_PAD, Engine as _};

/// `(created_at_ms, id)` position of the last record on a page.
///
/// The pair is required so two records created in the same millisecond still
/// have a total order. The wire form is base64url of `"{ms}\n{id}"`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct KeysetCursor {
    pub created_at_ms: i64,
    pub id: String,
}

impl KeysetCursor {
    pub fn new(created_at_ms: i64, id: impl Into<String>) -> Self {
        Self {
            created_at_ms,
            id: id.into(),
        }
    }

    pub fn encode(&self) -> String {
        URL_SAFE_NO_PAD.encode(format!("{}\n{}", self.created_at_ms, self.id))
    }

    pub fn decode(value: &str) -> Option<Self> {
        let bytes = URL_SAFE_NO_PAD.decode(value).ok()?;
        let text = String::from_utf8(bytes).ok()?;
        let (created_at_ms, id) = text.split_once('\n')?;
        if id.is_empty() {
            return None;
        }
        Some(Self {
            created_at_ms: created_at_ms.parse().ok()?,
            id: id.to_owned(),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cursors_round_trip_and_reject_garbage() {
        let cursor = KeysetCursor::new(1_700_000_000_123, "call-1");
        let encoded = cursor.encode();
        assert_eq!(KeysetCursor::decode(&encoded), Some(cursor));
        assert_eq!(KeysetCursor::decode("not-a-cursor"), None);
        assert_eq!(KeysetCursor::decode(""), None);
    }
}
