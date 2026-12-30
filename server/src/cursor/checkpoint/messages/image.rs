//! Decodes inline Cursor checkpoint images without fetching external resources.
use crate::{model::ContentPart, Error, Result};
use base64::{engine::general_purpose::STANDARD, Engine};
use serde_json::Value;

pub(super) fn decode(part: &Value, position: usize) -> Result<ContentPart> {
    let error = |cause: &str| Error::Protocol(format!("Cursor image part {position}: {cause}"));
    let bytes = part
        .get("image")
        .or_else(|| part.get("data"))
        .ok_or_else(|| error("missing image data"))?;
    let mut mime = None;
    let mut set_mime = |s: &str| -> Result<()> {
        let value = s.trim().to_ascii_lowercase();
        if !value.strip_prefix("image/").is_some_and(|suffix| {
            !suffix.is_empty()
                && suffix
                    .bytes()
                    .all(|c| c.is_ascii_alphanumeric() || b".+-_".contains(&c))
        }) {
            return Err(error("invalid MIME type"));
        }
        if mime.as_ref().is_some_and(|m| m != &value) {
            return Err(error("conflicting MIME types"));
        }
        mime = Some(value);
        Ok(())
    };
    for key in ["mimeType", "mediaType"] {
        if let Some(v) = part.get(key) {
            set_mime(v.as_str().ok_or_else(|| error("invalid MIME type"))?)?;
        }
    }
    const LIMIT: usize = crate::api::cursor::body::BIDI_APPEND_LIMIT;
    let data = match bytes {
        Value::String(s) => {
            let encoded = if let Some(url) = s.strip_prefix("data:") {
                let (kind, payload) = url
                    .split_once(";base64,")
                    .ok_or_else(|| error("invalid image data URL"))?;
                set_mime(kind)?;
                payload
            } else {
                s.as_str()
            };
            if encoded.len() > LIMIT.div_ceil(3) * 4 {
                return Err(error("base64 image exceeds limit"));
            }
            STANDARD
                .decode(encoded)
                .map_err(|_| error("invalid base64 image"))?
        }
        Value::Object(obj) if obj.get("__type").is_none_or(|v| v == "Uint8Array") => {
            let hex = obj
                .get("hex")
                .and_then(Value::as_str)
                .ok_or_else(|| error("missing Uint8Array hex"))?;
            if hex.len() > LIMIT * 2 {
                return Err(error("hex image exceeds limit"));
            }
            hex::decode(hex).map_err(|_| error("invalid Uint8Array hex"))?
        }
        _ => return Err(error("unsupported encoding")),
    };
    if data.is_empty() || data.len() > LIMIT {
        return Err(error("invalid image length"));
    }
    Ok(ContentPart::Image {
        mime_type: mime.ok_or_else(|| error("missing MIME type"))?,
        data,
    })
}
