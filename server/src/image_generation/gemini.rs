use super::*;

pub(super) fn endpoint(m: &ModelConfig) -> Result<String> {
    let mut url = reqwest::Url::parse(&m.request_url()?)
        .map_err(|_| Error::Config("Invalid Gemini URL".into()))?;
    let path = url.path().trim_end_matches('/').to_owned();
    if !url.username().is_empty()
        || url.password().is_some()
        || path.ends_with(":streamGenerateContent")
        || url.query_pairs().any(|(k, v)| k == "alt" && v == "sse")
    {
        return Err(Error::Config(
            "Use a Gemini base URL or generateContent endpoint".into(),
        ));
    }
    if !m.use_full_url && !path.ends_with(":generateContent") {
        let id = m.model_id.strip_prefix("models/").unwrap_or(&m.model_id);
        if id.contains('/') || id.is_empty() {
            return Err(Error::Config("Invalid Gemini model ID".into()));
        }
        url.set_path(&format!("{path}/models/{id}:generateContent"));
    }
    Ok(url.to_string())
}
pub(super) fn body(prompt: &str, size: &str) -> serde_json::Value {
    let ratio = match size {
        "1536x1024" => "3:2",
        "1024x1536" => "2:3",
        _ => "1:1",
    };
    json!({"contents":[{"parts":[{"text":prompt}]}],"generationConfig":{"responseModalities":["TEXT","IMAGE"],"imageConfig":{"aspectRatio":ratio}}})
}
pub(super) fn decode(bytes: &[u8]) -> Result<(Picture, Option<crate::model::Usage>)> {
    let value: serde_json::Value = serde_json::from_slice(bytes)?;
    let mut images = value["candidates"][0]["content"]["parts"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|p| p["thought"] != true)
        .filter_map(|p| p.get("inlineData").or_else(|| p.get("inline_data")))
        .filter_map(|d| d["data"].as_str());
    let Some(data) = images.next().filter(|_| images.next().is_none()) else {
        return Err(Error::Provider("Expected one Gemini image".into()));
    };
    let picture = output::decode_png(data)?;
    let usage = value
        .get("usageMetadata")
        .map(|u| crate::provider::native_usage(ProviderType::Gemini, u));
    Ok((picture, usage))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn image_generation_gemini_decodes_one_png() {
        use base64::{engine::general_purpose::STANDARD, Engine};
        let mut png = std::io::Cursor::new(Vec::new());
        image::RgbaImage::new(3, 2)
            .write_to(&mut png, image::ImageFormat::Png)
            .unwrap();
        let part =
            json!({"inlineData":{"mimeType":"image/png","data":STANDARD.encode(png.get_ref())}});
        let response = |parts: serde_json::Value| {
            serde_json::to_vec(&json!({"candidates":[{"content":{"parts":parts}}]})).unwrap()
        };
        let (picture, _) = decode(&response(json!([{"text":"leaf"}, part]))).unwrap();
        assert_eq!(&picture.bytes, png.get_ref());
        assert!(decode(&response(json!([part, part]))).is_err());
    }

    #[test]
    fn image_generation_gemini_formats_request_and_rejects_text() {
        assert_eq!(
            body("leaf", "1024x1536")["generationConfig"]["imageConfig"]["aspectRatio"],
            "2:3"
        );
        assert!(
            decode(br#"{"candidates":[{"content":{"parts":[{"text":"no image"}]}}]}"#).is_err()
        );
    }
}
