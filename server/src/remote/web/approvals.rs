//! Local approval state belongs to a single authenticated presence generation.
use super::{denied, presence::key};
use crate::Result;
use control_api::{WebBrowserDecision, WebBrowserRequest, WebConnectionView};
use remote_web_crypto::{
    browser_grant::{Attempt, Grant},
    device::{Device, Role},
};
use serde::Deserialize;
use serde_json::{json, Value};
use uuid::Uuid;

#[derive(Deserialize)]
pub(super) struct Snapshot {
    #[serde(rename = "type")]
    kind: String,
    requests: Vec<Pending>,
    grants: Vec<WebConnectionView>,
}
#[derive(Deserialize)]
struct Pending {
    id: Uuid,
    browser: Uuid,
    label: String,
    noise: String,
    signing: String,
    nonce: String,
    policy: i64,
    expires_ms: u64,
}
#[derive(Default)]
pub(super) struct Approvals {
    pending: Vec<(WebBrowserRequest, Attempt)>,
    grants: Vec<WebConnectionView>,
    commands: Vec<Value>,
}
fn now() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis() as u64
}
impl Approvals {
    pub(super) fn snapshot(
        &mut self,
        s: Option<Snapshot>,
        desktop: Device,
        generation: u64,
        version: i64,
    ) -> Result<Vec<Value>> {
        let Some(s) = s else {
            *self = Self::default();
            return Ok(Vec::new());
        };
        if s.kind != "browser_grant_v1" || s.requests.len() > 3 || s.grants.len() > 64 {
            return Err(denied());
        }
        let mut rows = Vec::new();
        for r in s.requests {
            if r.expires_ms <= now() || version != r.policy {
                continue;
            }
            let browser = Device {
                role: Role::Browser,
                trust: desktop.trust,
                id: *r.browser.as_bytes(),
                noise: key(&r.noise)?,
                signing: key(&r.signing)?,
            };
            let grant = Grant {
                browser,
                desktop,
                id: *r.id.as_bytes(),
            };
            if !grant.valid() {
                continue;
            }
            let a = Attempt {
                grant,
                nonce: key(&r.nonce)?,
                policy: version as u64,
                generation,
                expires_ms: r.expires_ms,
            };
            rows.push((
                WebBrowserRequest {
                    id: r.id.to_string(),
                    code: a.code(),
                    name: r.label,
                    expires_ms: r.expires_ms,
                    generation,
                },
                a,
            ));
        }
        self.pending = rows;
        self.grants = s.grants;
        Ok(std::mem::take(&mut self.commands))
    }
    pub(super) fn status(&self, status: &mut super::Status) {
        status.browser_requests = self
            .pending
            .iter()
            .filter(|(r, _)| r.expires_ms > now())
            .map(|(r, _)| r.clone())
            .collect();
        status.browser_grants = self.grants.clone();
    }
    pub(super) fn decide(&mut self, input: WebBrowserDecision, seed: &[u8; 32]) -> Result<()> {
        let index = self
            .pending
            .iter()
            .position(|(r, _)| {
                r.id == input.id
                    && r.generation == input.generation
                    && r.code == input.code
                    && r.expires_ms > now()
            })
            .ok_or_else(denied)?;
        let (_, a) = self.pending.remove(index);
        let proof = if input.approve {
            a.grant.sign(seed).ok_or_else(denied)?.to_vec()
        } else {
            Vec::new()
        };
        let decision = a.decide(seed, input.approve).ok_or_else(denied)?;
        self.commands.push(json!({"action":"browser_decision","id":input.id,"approve":input.approve,"proof":proof,"decision":decision.to_vec()}));
        Ok(())
    }
    pub(super) fn revoke(&mut self, id: String) -> Result<()> {
        let index = self
            .grants
            .iter()
            .position(|g| g.id == id)
            .ok_or_else(denied)?;
        self.grants.remove(index);
        self.commands.push(json!({"action":"revoke_grant","id":id}));
        Ok(())
    }
}
