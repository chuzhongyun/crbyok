use super::{
    account::Auth,
    client::Endpoint,
    denied,
    identity::{random, revoke_slot, Identity},
};
use crate::{
    secrets,
    storage::{Store, WebBinding},
    Result,
};
use remote_web_crypto::{
    device::{public, Device, Recovery, Role, Trust},
    generate_keypair,
};
use serde_json::json;
use std::{
    io::{Read, Write},
    path::Path,
};
use zeroize::Zeroizing;

fn recovery(auth: &Auth, path: &Path) -> Result<Recovery> {
    if !path.is_absolute() || path.extension().and_then(|x| x.to_str()) != Some("crbyok") {
        return Err(denied());
    }
    let c = &auth.challenge;
    let account = *c.account_id.as_bytes();
    let trust = if let Some(root) = c.root {
        Trust {
            account,
            epoch: c.epoch,
            root,
        }
    } else {
        let kit = Recovery::create(account, c.epoch, &random()?);
        let mut f = std::fs::OpenOptions::new();
        f.write(true).create_new(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            f.mode(0o600);
        }
        let mut file = f.open(path)?;
        file.write_all(&kit.export())?;
        file.sync_all()?;
        kit.trust()
    };
    let mut contents = Zeroizing::new(Vec::new());
    if !path.symlink_metadata()?.is_file() {
        return Err(denied());
    }
    std::fs::File::open(path)?
        .take(256)
        .read_to_end(&mut contents)?;
    Recovery::import(&contents, trust).ok_or_else(denied)
}

pub struct Prepared {
    pub auth: Auth,
    pub binding: WebBinding,
    pub identity: Identity,
    pub revoke: [u8; 32],
    pub response: Vec<u8>,
}
impl Prepared {
    pub fn new(auth: Auth, input: control_api::WebBindInput) -> Result<Self> {
        let dialog = rfd::FileDialog::new().add_filter("CR BYOK", &["crbyok"]);
        let path = if auth.challenge.root.is_none() {
            dialog.set_file_name("CR-BYOK-recovery.crbyok").save_file()
        } else {
            dialog.pick_file()
        }
        .ok_or_else(denied)?;
        let kit = recovery(&auth, &path)?;
        let c = &auth.challenge;
        let (sk, pk) = generate_keypair().map_err(|_| denied())?;
        let identity = Identity {
            noise: sk.try_into().map_err(|_| denied())?,
            public: pk.try_into().map_err(|_| denied())?,
            signing: random()?,
            credential: random()?,
        };
        let device = Device {
            trust: kit.trust(),
            role: Role::Desktop,
            id: *c.id.as_bytes(),
            signing: public(&identity.signing),
            noise: identity.public,
        };
        let response = device
            .respond(&identity.signing, &c.nonce)
            .ok_or_else(denied)?
            .to_vec();
        let binding = WebBinding {
            id: c.id.to_string(),
            account: c.account_id.to_string(),
            issuer: auth.endpoint.issuer.clone(),
            origin: auth.endpoint.origin.clone(),
            desktop: hex::encode(identity.public),
            label: input.label.trim().to_owned(),
            root: kit.trust().root,
            epoch: c.epoch as i64,
            proof: kit.sign(&device).ok_or_else(denied)?.to_vec(),
            state: "pending".into(),
            grant: input.grant,
            version: 1,
        };
        Ok(Self {
            auth,
            binding,
            identity,
            revoke: random()?,
            response,
        })
    }
    pub async fn confirm(&self) -> Result<()> {
        let b = &self.binding;
        let d = self.identity.device(b)?;
        let payload = json!({"device":{"id":b.id,"label":b.label,"epoch":b.epoch,"root":b.root,"noise":d.noise,"signing":d.signing,"proof":b.proof,"response":self.response},"credential":self.identity.credential,"revoke":self.revoke});
        self.auth
            .endpoint
            .http
            .post(format!(
                "{}/api/v1/desktop/bindings/{}/confirm",
                b.origin, b.id
            ))
            .bearer_auth(self.auth.token.as_str())
            .json(&payload)
            .send()
            .await
            .map_err(|_| denied())?
            .error_for_status()
            .map_err(|_| denied())?;
        Ok(())
    }
}
pub async fn retire(store: &Store, b: &WebBinding, notify: bool) -> Result<()> {
    store.retire_web_binding(&b.id, notify).await?;
    Identity::erase(store, &b.id).await?;
    if !notify {
        secrets::delete_blocking(store.secrets(), revoke_slot(&b.id)).await?
    }
    Ok(())
}
pub fn retry(store: Store) {
    tokio::spawn(async move {
        let Ok(endpoint) = Endpoint::configured() else {
            return;
        };
        for attempt in 0..10 {
            let Ok(pending) = store.pending_web_revocations().await else {
                return;
            };
            if pending.is_empty() {
                return;
            }
            for (id, origin) in pending {
                if origin != endpoint.origin {
                    continue;
                }
                let Ok(Some(raw)) = secrets::get_blocking(store.secrets(), revoke_slot(&id)).await
                else {
                    continue;
                };
                let Ok(key) = hex::decode(raw) else { continue };
                let result = endpoint
                    .http
                    .delete(format!("{origin}/api/v1/desktop/bindings/{id}"))
                    .json(&key)
                    .send()
                    .await;
                if result.is_ok_and(|r| r.status().is_success() || r.status() == 404)
                    && store.finish_web_revocation(&id).await.is_ok()
                {
                    let _ = secrets::delete_blocking(store.secrets(), revoke_slot(&id)).await;
                }
            }
            tokio::time::sleep(super::client::retry_delay(attempt)).await;
        }
    });
}
