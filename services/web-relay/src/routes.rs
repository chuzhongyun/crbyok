use crate::limits::Permit;
use axum::extract::ws::WebSocket;
use ed25519_dalek::{Signature, VerifyingKey};
use parking_lot::Mutex;
use sha2::{Digest, Sha256};
use std::{collections::HashMap, sync::Arc};
use tokio::sync::oneshot;
use tokio_util::sync::CancellationToken;

pub(crate) type Peer = (WebSocket, Permit);
type Device = [u8; 32];
struct Entry {
    connection: String,
    owner: Device,
    generation: Arc<()>,
    stop: CancellationToken,
    waiting: Option<oneshot::Sender<Peer>>,
}
#[derive(Clone, Default)]
pub(crate) struct Routes(Arc<Mutex<HashMap<String, Entry>>>);
pub(crate) struct Lease {
    routes: Routes,
    id: String,
    generation: Arc<()>,
    pub stop: CancellationToken,
}
impl Drop for Lease {
    fn drop(&mut self) {
        let mut table = self.routes.0.lock();
        if table
            .get(&self.id)
            .is_some_and(|e| Arc::ptr_eq(&e.generation, &self.generation))
        {
            table.remove(&self.id);
        }
    }
}

pub(crate) fn verify(nonce: &[u8; 32], proof: &[u8]) -> Option<(String, Device)> {
    if proof.len() != 128 {
        return None;
    }
    let owner: Device = proof[..32].try_into().ok()?;
    let key = VerifyingKey::from_bytes(&owner).ok()?;
    let id = Sha256::new()
        .chain_update(b"crbyok/route/v1")
        .chain_update(owner)
        .chain_update(&proof[32..64])
        .finalize();
    let signed = [b"crbyok/register/v1".as_slice(), nonce, &id].concat();
    key.verify_strict(&signed, &Signature::from_slice(&proof[64..]).ok()?)
        .ok()?;
    Some((hex::encode(id), owner))
}
impl Routes {
    pub fn len(&self) -> usize {
        self.0.lock().len()
    }
    pub fn register(
        &self,
        id: &str,
        connection: &str,
        owner: Device,
        max: usize,
        shutdown: &CancellationToken,
    ) -> Option<(Lease, oneshot::Receiver<Peer>)> {
        let mut table = self.0.lock();
        if let Some(old) = table.get(id) {
            if old.owner != owner {
                return None;
            }
            old.stop.cancel();
        } else if table.values().filter(|e| e.owner == owner).count() >= max {
            return None;
        }
        let (tx, rx) = oneshot::channel();
        let lease = Lease {
            routes: self.clone(),
            id: id.into(),
            generation: Arc::new(()),
            stop: shutdown.child_token(),
        };
        table.insert(
            id.into(),
            Entry {
                connection: connection.to_owned(),
                owner,
                generation: lease.generation.clone(),
                stop: lease.stop.clone(),
                waiting: Some(tx),
            },
        );
        Some((lease, rx))
    }
    pub fn claim(&self, id: &str, connection: &str) -> Option<oneshot::Sender<Peer>> {
        self.0
            .lock()
            .get_mut(id)
            .filter(|e| e.connection == connection && !e.stop.is_cancelled())?
            .waiting
            .take()
    }
}
