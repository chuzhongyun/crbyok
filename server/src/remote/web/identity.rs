use super::denied;
use crate::{
    secrets,
    storage::{Store, WebBinding},
    Result,
};
use remote_web_crypto::device::{public, Device, Role, Trust};
use uuid::Uuid;
use zeroize::{Zeroize, Zeroizing};

pub(super) fn random<const N: usize>() -> Result<[u8; N]> {
    let mut b = [0; N];
    getrandom::fill(&mut b).map_err(|_| denied())?;
    Ok(b)
}
fn slot(id: &str) -> String {
    format!("remote/web_account_v1/{id}")
}
pub(super) fn revoke_slot(id: &str) -> String {
    format!("remote/web_revoke_v1/{id}")
}
#[derive(serde::Deserialize, serde::Serialize)]
pub(in crate::remote) struct Identity {
    pub signing: [u8; 32],
    pub noise: [u8; 32],
    pub public: [u8; 32],
    pub credential: [u8; 32],
}
impl Drop for Identity {
    fn drop(&mut self) {
        self.signing.zeroize();
        self.noise.zeroize();
        self.credential.zeroize();
    }
}
impl Identity {
    pub fn device(&self, b: &WebBinding) -> Result<Device> {
        let d = Device {
            trust: Trust {
                account: *Uuid::parse_str(&b.account)
                    .map_err(|_| denied())?
                    .as_bytes(),
                root: b.root,
                epoch: b.epoch as u64,
            },
            role: Role::Desktop,
            id: *Uuid::parse_str(&b.id).map_err(|_| denied())?.as_bytes(),
            noise: self.public,
            signing: public(&self.signing),
        };
        if b.desktop != hex::encode(self.public) || !d.verify(&b.proof) {
            return Err(denied());
        }
        Ok(d)
    }
    pub async fn load(store: &Store, b: &WebBinding) -> Result<Self> {
        let data = Zeroizing::new(
            secrets::get_blocking(store.secrets(), slot(&b.id))
                .await?
                .ok_or_else(denied)?,
        );
        let keys: Self = serde_json::from_str(&data).map_err(|_| denied())?;
        keys.device(b)?;
        Ok(keys)
    }
    pub async fn save(&self, store: &Store, id: &str, revoke: &[u8; 32]) -> Result<()> {
        secrets::set_blocking(store.secrets(), revoke_slot(id), hex::encode(revoke)).await?;
        secrets::set_blocking(store.secrets(), slot(id), serde_json::to_string(self)?).await
    }
    pub async fn erase(store: &Store, id: &str) -> Result<()> {
        secrets::delete_blocking(store.secrets(), slot(id)).await
    }
}
