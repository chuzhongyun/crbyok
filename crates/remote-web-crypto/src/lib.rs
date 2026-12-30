#[cfg(target_arch = "wasm32")]
mod account_browser;
pub mod browser_grant;
pub mod device;
use snow::{Builder, HandshakeState, TransportState};

const PATTERN: &str = "Noise_XX_25519_ChaChaPoly_SHA256";
const MAX_NOISE_MESSAGE: usize = 65_535;

pub fn generate_keypair() -> Result<(Vec<u8>, Vec<u8>), String> {
    let keypair = Builder::new(PATTERN.parse().map_err(|e: snow::Error| e.to_string())?)
        .generate_keypair()
        .map_err(|e| e.to_string())?;
    Ok((keypair.private, keypair.public))
}

pub struct Handshake(HandshakeState);
impl Handshake {
    pub fn new(initiator: bool, secret: &[u8], prologue: &[u8]) -> Result<Self, String> {
        let builder = Builder::new(PATTERN.parse().map_err(|e: snow::Error| e.to_string())?)
            .local_private_key(secret)
            .map_err(|e| e.to_string())?
            .prologue(prologue)
            .map_err(|e| e.to_string())?;
        let state = if initiator {
            builder.build_initiator()
        } else {
            builder.build_responder()
        }
        .map_err(|e| e.to_string())?;
        Ok(Self(state))
    }
    pub fn write(&mut self, bytes: &[u8]) -> Result<Vec<u8>, String> {
        let mut out = vec![0; MAX_NOISE_MESSAGE];
        let n = self
            .0
            .write_message(bytes, &mut out)
            .map_err(|e| e.to_string())?;
        out.truncate(n);
        Ok(out)
    }
    pub fn read(&mut self, bytes: &[u8]) -> Result<Vec<u8>, String> {
        let mut out = vec![0; MAX_NOISE_MESSAGE];
        let n = self
            .0
            .read_message(bytes, &mut out)
            .map_err(|e| e.to_string())?;
        out.truncate(n);
        Ok(out)
    }
    pub fn peer(&self) -> Option<Vec<u8>> {
        self.0.get_remote_static().map(<[u8]>::to_vec)
    }
    pub fn verification_code(&self) -> Result<String, String> {
        if !self.0.is_handshake_finished() {
            return Err("incomplete handshake".into());
        }
        let h = self.0.get_handshake_hash();
        Ok(format!("{:02X}{:02X}-{:02X}{:02X}", h[0], h[1], h[2], h[3]))
    }
    pub fn finish(self, expected_peer: &[u8]) -> Result<Transport, String> {
        if self.0.get_remote_static() != Some(expected_peer) {
            return Err("peer identity mismatch".into());
        }
        Ok(Transport(
            self.0.into_transport_mode().map_err(|e| e.to_string())?,
        ))
    }
}
pub struct Transport(TransportState);
impl Transport {
    pub fn write(&mut self, bytes: &[u8]) -> Result<Vec<u8>, String> {
        let mut out = vec![0; MAX_NOISE_MESSAGE];
        let n = self
            .0
            .write_message(bytes, &mut out)
            .map_err(|e| e.to_string())?;
        out.truncate(n);
        Ok(out)
    }
    pub fn read(&mut self, bytes: &[u8]) -> Result<Vec<u8>, String> {
        let mut out = vec![0; MAX_NOISE_MESSAGE];
        let n = self
            .0
            .read_message(bytes, &mut out)
            .map_err(|e| e.to_string())?;
        out.truncate(n);
        Ok(out)
    }
}

#[cfg(target_arch = "wasm32")]
mod browser {
    use super::{generate_keypair, Handshake, Transport};
    use wasm_bindgen::prelude::*;

    fn js_error(error: String) -> JsValue {
        JsValue::from_str(&error)
    }

    #[wasm_bindgen]
    pub fn generate_identity() -> Result<Vec<u8>, JsValue> {
        let (mut private, public) = generate_keypair().map_err(js_error)?;
        private.extend(public);
        Ok(private)
    }

    #[wasm_bindgen]
    pub struct WebHandshake {
        state: Option<Handshake>,
    }
    #[wasm_bindgen]
    impl WebHandshake {
        #[wasm_bindgen(constructor)]
        pub fn new(initiator: bool, private: &[u8], prologue: &[u8]) -> Result<Self, JsValue> {
            Ok(Self {
                state: Some(Handshake::new(initiator, private, prologue).map_err(js_error)?),
            })
        }
        pub fn write(&mut self, payload: &[u8]) -> Result<Vec<u8>, JsValue> {
            self.state
                .as_mut()
                .ok_or_else(|| JsValue::from_str("handshake closed"))?
                .write(payload)
                .map_err(js_error)
        }
        pub fn read(&mut self, message: &[u8]) -> Result<Vec<u8>, JsValue> {
            self.state
                .as_mut()
                .ok_or_else(|| JsValue::from_str("handshake closed"))?
                .read(message)
                .map_err(js_error)
        }
        pub fn peer(&self) -> Result<Vec<u8>, JsValue> {
            self.state
                .as_ref()
                .and_then(Handshake::peer)
                .ok_or_else(|| JsValue::from_str("peer identity unavailable"))
        }
        pub fn verification_code(&self) -> Result<String, JsValue> {
            self.state
                .as_ref()
                .ok_or_else(|| JsValue::from_str("handshake closed"))?
                .verification_code()
                .map_err(js_error)
        }
        pub fn finish(&mut self, expected_peer: &[u8]) -> Result<WebTransport, JsValue> {
            let state = self
                .state
                .take()
                .ok_or_else(|| JsValue::from_str("handshake closed"))?;
            Ok(WebTransport {
                state: state.finish(expected_peer).map_err(js_error)?,
            })
        }
    }
    #[wasm_bindgen]
    pub struct WebTransport {
        state: Transport,
    }
    #[wasm_bindgen]
    impl WebTransport {
        pub fn write(&mut self, payload: &[u8]) -> Result<Vec<u8>, JsValue> {
            self.state.write(payload).map_err(js_error)
        }
        pub fn read(&mut self, message: &[u8]) -> Result<Vec<u8>, JsValue> {
            self.state.read(message).map_err(js_error)
        }
    }
}

#[cfg(not(target_arch = "wasm32"))]
pub mod route;
