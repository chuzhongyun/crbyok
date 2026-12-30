//! A group may strengthen privacy, never grant a provider an exemption.
use super::Grant;
use crate::redaction::{RedactionAction, RedactionDecision, RedactionSettings};

impl Grant {
    pub(crate) fn apply_privacy(&self, settings: &mut RedactionSettings) {
        if self.always_mask || self.review_sensitive {
            settings.enabled = true;
            settings.unmasked_providers.clear();
            if !settings.is_active() {
                settings.mask_secrets = true;
            }
        }
        if self.always_mask {
            settings.sensitive_route_model_id = None;
            for action in settings.actions.values_mut() {
                if *action == RedactionAction::Warn {
                    *action = RedactionAction::Mask;
                }
            }
        }
    }
}
pub(crate) fn screen(decision: RedactionDecision) -> RedactionDecision {
    let (invocation, mut audit) = match decision {
        RedactionDecision::Proceed {
            invocation,
            audit: Some(audit),
        } if !audit.items.is_empty() || audit.model_degraded => (invocation, audit),
        RedactionDecision::Reroute {
            invocation, audit, ..
        } => (invocation, audit),
        other => return other,
    };
    audit.blocked = true;
    audit.rerouted_to = None;
    for item in &mut audit.items {
        item.action = RedactionAction::Block;
    }
    RedactionDecision::Block {
        invocation,
        audit,
        reason: "Routing group privacy screening blocked this request".into(),
    }
}
