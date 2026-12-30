//! Pure eligibility checks shared by previews and real requests.
use super::{Catalog, Health};
use control_api::{RoutePreviewInput, RouteStrategy, RoutingRow};

impl Catalog {
    pub fn plan(
        &mut self,
        req: &RoutePreviewInput,
        health: &Health,
        preview: bool,
        bound: bool,
    ) -> Vec<RoutingRow> {
        for a in self.models.values_mut() {
            if let Some(pool) = a.pool.as_mut() {
                pool.filter_cooling(|id| health.remaining(&account_key(&a.destination, id)));
            }
        }
        req.group
            .members
            .iter()
            .map(|m| {
                let mut row = RoutingRow {
                    accounts: vec![],
                    matched_rule: None,
                    missing_metric: false,
                    model_id: m.model_id.clone(),
                    label: m.model_id.clone(),
                    host: String::new(),
                    destination: String::new(),
                    protocol: String::new(),
                    context: 0,
                    cooldown_seconds: 0,
                    reason: "unavailable".into(),
                    accounts_ready: None,
                    accounts_total: None,
                    quota_percent: None,
                    quota_reset_ms: None,
                    rank: None,
                };
                let Some(a) = self.models.get(&m.model_id) else {
                    return row;
                };
                row.label = a.label.clone();
                row.host = a.host.clone();
                row.destination = a.destination.clone();
                row.protocol = a.protocol.clone();
                row.context = a.context.unwrap_or(0);
                row.cooldown_seconds = health.remaining(&a.destination);
                let mut availability = "ready";
                if let Some(pool) = &a.pool {
                    row.accounts = pool.ids();
                    row.accounts_ready = Some(pool.ready);
                    row.accounts_total = Some(pool.total);
                    if let Some(q) = pool.quota() {
                        row.quota_percent = Some(q.remaining);
                        row.quota_reset_ms = Some(q.reset);
                    }
                    availability = pool.reason();
                    if availability == "cooldown" {
                        row.cooldown_seconds = row.cooldown_seconds.max(pool.retry_seconds);
                    }
                }
                let overhead = match a.protocol.as_str() {
                    "openai-responses" => 16,
                    "anthropic" | "gemini" => 12,
                    _ => 8,
                };
                let reserve = match (req.output_tokens, req.group.policy.output) {
                    (0, 0) => a.limit.unwrap_or(4096).min(4096),
                    (0, cap) => cap,
                    (requested, _) => requested,
                };
                let reserve = if req.group.policy.output > 0 {
                    reserve
                        .min(req.group.policy.output)
                        .min(a.limit.unwrap_or(u64::MAX))
                } else {
                    reserve
                };
                let needed = req
                    .input_tokens
                    .saturating_add(reserve)
                    .saturating_add(overhead)
                    .saturating_add(if req.tools { 32 } else { 0 });
                let effort = effort_for(m, &req.effort, &a.levels, &req.group.policy);
                row.reason = if !m.enabled {
                    "disabled"
                } else if !self.linked(m, &req.entry) {
                    "linked"
                } else if !m.options.accounts.is_empty() && a.pool.is_none() {
                    "no_account"
                } else if !req.group.entries.contains(&req.entry) || !a.visible(&req.entry) {
                    "permission"
                } else if !preview && m.destination != a.destination {
                    "destination"
                } else if !bound
                    && req.group.strategy == RouteStrategy::Manual
                    && req.group.manual_target.as_ref() != Some(&m.model_id)
                {
                    "manual"
                } else if !a.credential {
                    "credential"
                } else if req.images && !a.images {
                    "images"
                } else if needed > a.context_budget()
                    || (req.group.policy.context > 0 && needed > req.group.policy.context)
                {
                    "context"
                } else if req.group.policy.output == 0
                    && a.limit.is_some_and(|n| n < req.output_tokens)
                {
                    "output"
                } else if effort.is_none() {
                    "effort"
                } else if row.cooldown_seconds > 0 {
                    "cooldown"
                } else {
                    availability
                }
                .into();
                row
            })
            .collect()
    }
}

pub(super) fn account_key(dest: &str, account: &str) -> String {
    format!("account:{dest}:{account}")
}

// An empty effort means a normal request, not an instruction to turn reasoning on.
pub(super) fn effort_for<'a>(
    member: &'a control_api::RoutingMember,
    requested: &'a str,
    levels: &'a [String],
    policy: &control_api::RoutePolicy,
) -> Option<&'a str> {
    let wanted = member.options.effort_for(requested);
    if wanted.is_empty() || wanted == "none" || levels.iter().any(|v| v == wanted) {
        return Some(wanted);
    }
    if policy.effort_levels.is_empty() && policy.classifier.is_empty() {
        return None;
    }
    let scale = ["none", "minimal", "low", "medium", "high", "xhigh", "max"];
    let rank = |s: &str| scale.iter().position(|v| *v == s);
    let index = rank(wanted)?;
    Some(
        levels
            .iter()
            .filter_map(|v| rank(v).map(|n| (index.abs_diff(n), n, v.as_str())))
            .min()
            .map_or("", |(_, _, s)| s),
    )
}
