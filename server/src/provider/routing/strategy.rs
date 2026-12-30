//! Read-only plans and new turns share one ordering algorithm.
use super::Catalog;
use control_api::{RoutePreviewInput, RouteStrategy, RoutingRow};
use parking_lot::Mutex;
use std::{collections::HashMap, sync::Arc};

#[derive(Default, Clone)]
struct Rotation {
    revision: String,
    credits: HashMap<String, i64>,
    draining: String,
}
#[derive(Default)]
struct State {
    rotations: HashMap<(String, String), Rotation>,
    latency: HashMap<String, i64>,
    active: HashMap<String, u32>,
}
#[derive(Clone, Default)]
pub(crate) struct Positions(Arc<Mutex<State>>);
pub(super) struct Slot(Positions, String);
impl Drop for Slot {
    fn drop(&mut self) {
        let mut state = self.0 .0.lock();
        if let Some(n) = state.active.get_mut(&self.1) {
            *n -= 1;
            if *n == 0 {
                state.active.remove(&self.1);
            }
        }
    }
}

pub(super) fn matching(req: &RoutePreviewInput) -> Option<usize> {
    if req.group.strategy == RouteStrategy::Manual {
        return None;
    }
    req.group.policy.rules.iter().position(|r| {
        r.entry.as_ref().is_none_or(|e| *e == req.entry)
            && req.input_tokens >= r.min_input
            // A blank preview carries no length measurement.
            && (r.max_input == 0 || (req.input_tokens > 0 && req.input_tokens <= r.max_input))
            && (!r.images || req.images)
            && (r.effort.is_empty() || r.effort == req.effort)
    })
}

impl Positions {
    pub(super) fn acquire(&self, id: &str, limit: u32) -> Option<Slot> {
        let mut s = self.0.lock();
        let n = s.active.entry(id.into()).or_default();
        if limit != 0 && *n >= limit {
            return None;
        }
        *n += 1;
        Some(Slot(self.clone(), id.into()))
    }
    pub(super) fn answered(&self, destination: &str, ms: i64) {
        let mut s = self.0.lock();
        s.latency
            .entry(destination.to_owned())
            .and_modify(|n| *n = (*n * 3 + ms) / 4)
            .or_insert(ms);
    }
    pub fn order(
        &self,
        req: &RoutePreviewInput,
        rows: &mut [RoutingRow],
        catalog: &Catalog,
        advance: bool,
    ) {
        use RouteStrategy::*;
        let g = &req.group;
        let mode = g.strategy;
        let rule = matching(req);
        if let Some(index) = rule {
            let r = &g.policy.rules[index];
            for row in rows.iter_mut() {
                if r.targets.contains(&row.model_id) {
                    row.matched_rule = Some(index as u32 + 1);
                } else if r.exclusive && row.reason == "ready" {
                    row.reason = "rule".into();
                }
            }
            rows.sort_by_key(|row| {
                r.targets
                    .iter()
                    .position(|t| *t == row.model_id)
                    .unwrap_or(usize::MAX)
            });
        }
        if !matches!(mode, Ordered | Manual) || rule.is_some() {
            rows.sort_by_key(|r| r.reason != "ready");
            let n = rows.iter().take_while(|r| r.reason == "ready").count();
            let ready = &mut rows[..n];
            let skip = ready
                .iter()
                .take_while(|r| r.matched_rule.is_some())
                .count();
            let rest = &mut ready[skip..];
            if !rest.is_empty() {
                let members: HashMap<_, _> = g.members.iter().map(|m| (&m.model_id, m)).collect();
                let price = |r: &RoutingRow| members[&r.model_id].options.price_micros;
                let quota = |r: &RoutingRow| {
                    catalog.models[&r.model_id]
                        .pool
                        .as_ref()
                        .and_then(|p| p.quota())
                };
                let now = crate::storage::now_ms();
                let comparable = quota(&rest[0]).is_some_and(|q| {
                    rest.iter()
                        .all(|r| quota(r).is_some_and(|v| v.unit == q.unit))
                });
                let mut s = self.0.lock();
                let mut missing = false;
                match mode {
                    Rotate | Weighted | Drain | PaceDrain => {
                        let key = (g.id.clone(), format!("{:?}", req.entry));
                        let mut rot = s
                            .rotations
                            .get(&key)
                            .filter(|v| v.revision == g.revision)
                            .cloned()
                            .unwrap_or_default();
                        rot.revision = g.revision.clone();
                        let mut chosen = 0;
                        if matches!(mode, Rotate | Weighted) {
                            let mut total = 0;
                            let mut best = i64::MIN;
                            for (i, r) in rest.iter().enumerate() {
                                let weight = if mode == Weighted {
                                    members[&r.model_id].weight.clamp(1, 100) as i64
                                } else {
                                    1
                                };
                                total += weight;
                                let credit = rot.credits.entry(r.model_id.clone()).or_default();
                                *credit += weight;
                                if *credit > best {
                                    best = *credit;
                                    chosen = i;
                                }
                            }
                            *rot.credits
                                .entry(rest[chosen].model_id.clone())
                                .or_default() -= total;
                            rest.rotate_left(chosen);
                        } else {
                            if mode == PaceDrain {
                                if comparable {
                                    rest.sort_by_key(|r| r.quota_reset_ms);
                                } else {
                                    missing = true;
                                }
                            }
                            if let Some(i) = rest.iter().position(|r| {
                                r.model_id == rot.draining && r.quota_percent != Some(0)
                            }) {
                                rest[..=i].rotate_right(1);
                            }
                            rest.sort_by_key(|r| r.quota_percent == Some(0));
                            rot.draining = rest[0].model_id.clone();
                        }
                        if advance && skip == 0 {
                            s.rotations.insert(key, rot);
                        }
                    }
                    Quota | Usage | Pace if comparable => {
                        rest.sort_by_key(|r| {
                            let left = r.quota_percent.unwrap_or_default() as i64;
                            let reset = r.quota_reset_ms.unwrap_or_default();
                            match mode {
                                Quota => (left < 10, if left >= 10 { reset } else { -left }),
                                Pace => (
                                    false,
                                    -(left * 1_000_000_000 / reset.saturating_sub(now).max(1)),
                                ),
                                _ => (false, -left),
                            }
                        });
                    }
                    Free | Cheap | FreeCheap | Expiring
                        if rest.iter().all(|r| price(r).is_some()) =>
                    {
                        let free_known = rest
                            .iter()
                            .all(|r| price(r) != Some(0) || r.quota_reset_ms.is_some());
                        if matches!(mode, Expiring | FreeCheap) && !free_known {
                            missing = true;
                        } else {
                            rest.sort_by_key(|r| {
                                let cost = price(r).unwrap_or_default();
                                let free = cost == 0;
                                let reset = if free && matches!(mode, Expiring | FreeCheap) {
                                    r.quota_reset_ms
                                } else {
                                    None
                                };
                                (
                                    !free,
                                    reset,
                                    if matches!(mode, Cheap | FreeCheap) {
                                        cost
                                    } else {
                                        0
                                    },
                                )
                            });
                        }
                    }
                    Fit if rest.iter().all(|r| r.context > 0) => rest.sort_by_key(|r| r.context),
                    Fast if rest.iter().all(|r| s.latency.contains_key(&r.destination)) => {
                        rest.sort_by_key(|r| s.latency[&r.destination])
                    }
                    Ordered | Manual => {}
                    _ => missing = true,
                }
                if missing {
                    for row in rest {
                        row.missing_metric = true;
                    }
                }
            }
        }
        for (i, r) in rows.iter_mut().filter(|r| r.reason == "ready").enumerate() {
            r.rank = Some(i as u32 + 1);
        }
    }
}
