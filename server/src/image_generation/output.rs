use crate::{
    model::{ProviderType, Usage},
    Error, Result,
};
use base64::{engine::general_purpose::STANDARD, Engine};
use image::{ImageFormat, ImageReader};
use std::io::Cursor;

pub(crate) struct Picture {
    pub bytes: Vec<u8>,
    pub preview: String,
}

pub(super) fn decode(response: &[u8]) -> Result<(Picture, Option<Usage>)> {
    let invalid = || Error::Provider("Expected one valid Base64 PNG from image provider".into());
    let value: serde_json::Value = serde_json::from_slice(response).map_err(|_| invalid())?;
    let [item] = value["data"].as_array().ok_or_else(invalid)?.as_slice() else {
        return Err(invalid());
    };
    if item["url"].is_string() && !item["b64_json"].is_string() {
        return Err(Error::Provider(
            "URL image responses are unsupported. Configure Base64 PNG output.".into(),
        ));
    }
    let picture = decode_png(item["b64_json"].as_str().ok_or_else(invalid)?)?;
    let usage = value
        .get("usage")
        .filter(|v| v.is_object())
        .map(|v| crate::provider::native_usage(ProviderType::OpenAiImages, v));
    Ok((picture, usage))
}

pub(super) fn decode_png(data: &str) -> Result<Picture> {
    let invalid = || Error::Provider("Expected one valid Base64 PNG from image provider".into());
    if data.len() > 24 * 1024 * 1024 {
        return Err(invalid());
    }
    let bytes = STANDARD.decode(data).map_err(|_| invalid())?;
    let (w, h) = ImageReader::with_format(Cursor::new(&bytes), ImageFormat::Png)
        .into_dimensions()
        .map_err(|_| invalid())?;
    if w == 0 || h == 0 || w > 8192 || h > 8192 || u64::from(w) * u64::from(h) > 16_777_216 {
        return Err(invalid());
    }
    let mut reader = ImageReader::with_format(Cursor::new(&bytes), ImageFormat::Png);
    let mut limits = image::Limits::default();
    limits.max_alloc = Some(128 * 1024 * 1024);
    reader.limits(limits);
    let image = reader.decode().map_err(|_| invalid())?;
    let mut out = Cursor::new(Vec::new());
    image
        .thumbnail(512, 512)
        .to_rgba8()
        .write_to(&mut out, ImageFormat::Png)
        .map_err(|_| invalid())?;
    Ok(Picture {
        bytes,
        preview: STANDARD.encode(out.into_inner()),
    })
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn image_generation_validates_response() {
        for input in [
            r#"{"data":[{"url":"https://example.invalid"}]}"#,
            r#"{"data":[{"b64_json":"YQ=="}]}"#,
            r#"{"data":[]}"#,
        ] {
            assert!(decode(input.as_bytes()).is_err());
        }
        let mut png = Cursor::new(Vec::new());
        image::RgbaImage::new(3, 2)
            .write_to(&mut png, ImageFormat::Png)
            .unwrap();
        let result = serde_json::json!({"data":[{"b64_json":STANDARD.encode(png.get_ref())}],"usage":{"total_tokens":3}});
        let (picture, usage) = decode(&serde_json::to_vec(&result).unwrap()).unwrap();
        assert_eq!(&picture.bytes, png.get_ref());
        assert_eq!(usage.unwrap().total_tokens, Some(3));
        assert!(!picture.preview.is_empty());
    }
}
