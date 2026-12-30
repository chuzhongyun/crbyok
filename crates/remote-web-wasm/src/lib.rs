//! Browser bindings for the shared v2 mirror.
use remote_protocol::{SessionDelta, SessionMirrorClient};
use wasm_bindgen::prelude::*;

#[wasm_bindgen]
pub struct WebMirror(SessionMirrorClient);

#[wasm_bindgen]
impl WebMirror {
    #[wasm_bindgen(constructor)]
    pub fn new(session_id: String) -> Self {
        Self(SessionMirrorClient::new(session_id))
    }

    pub fn apply(&mut self, json: &str) -> Result<String, JsValue> {
        self.update(json)?;
        serde_json::to_string(&self.0.items).map_err(|e| JsValue::from_str(&e.to_string()))
    }

    pub fn apply_view(&mut self, json: &str) -> Result<String, JsValue> {
        self.update(json)?;
        Ok(self.view())
    }

    pub fn prepend(&mut self, items: &str, earlier: bool) -> Result<String, JsValue> {
        let items = serde_json::from_str(items).map_err(|e| JsValue::from_str(&e.to_string()))?;
        self.0.prepend_earlier(items, earlier);
        Ok(self.view())
    }
}

impl WebMirror {
    fn view(&self) -> String {
        let m = &self.0;
        serde_json::json!({"session_id":m.session_id,"state":m.state,"active_turn_id":m.active_turn_id,
        "items":m.items,"pending_interactions":m.pending_interactions,"earlier":m.earlier,
        "context_usage":m.context_usage,"mode":m.mode,"file_changes":m.file_changes,"queued_turns":m.queued_turns}).to_string()
    }
    fn update(&mut self, json: &str) -> Result<(), JsValue> {
        let delta: SessionDelta =
            serde_json::from_str(json).map_err(|e| JsValue::from_str(&e.to_string()))?;
        self.0
            .apply_delta(delta)
            .map_err(|_| JsValue::from_str("mirror resynchronization required"))
    }
}
