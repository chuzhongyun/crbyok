//! Ciphertext only. One writer per session, with bounded write latency.
use super::{
    client::{self, Socket},
    denied,
};
use crate::Result;
const MAX: usize = 48 * 1024 + 16;
pub(super) enum Frames {
    Relay(Box<Socket>),
    Direct(super::rtc::Direct),
}
impl Frames {
    pub fn relay(socket: Socket) -> Self {
        Self::Relay(Box::new(socket))
    }
    pub async fn receive(&mut self) -> Result<Vec<u8>> {
        let bytes = match self {
            Self::Direct(peer) => peer.receive().await?,
            Self::Relay(socket) => client::binary(socket).await?,
        };
        if bytes.is_empty() || bytes.len() > MAX {
            return Err(denied());
        }
        Ok(bytes)
    }
    pub async fn send(&mut self, data: Vec<u8>) -> Result<()> {
        if data.is_empty() || data.len() > MAX {
            return Err(denied());
        }
        match self {
            Self::Direct(peer) => peer.send(data).await,
            Self::Relay(socket) => client::send(socket, data).await,
        }
    }
}
