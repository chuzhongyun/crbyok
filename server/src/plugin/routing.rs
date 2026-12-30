//! Read-only route snapshots and non-blocking account reservations.
use super::{
    scheduler::{effective_concurrency, ResourceSlotGuard},
    state::{now_ms, ResourceRecord, ResourceState},
    PluginModelDescriptor, PluginRegistry,
};
use crate::Result;
use control_api::RouteStrategy;
use sha2::{Digest, Sha256};
use std::collections::HashSet;

#[derive(Clone, Debug)]
pub(crate) struct Quota {
    pub unit: String,
    pub remaining: u32,
    pub reset: i64,
}

// OpenCode's cached percent windows are comparable only with matching units.
// Never invoke usage hooks, parse display strings or export the underlying data.
fn quota(data: &serde_json::Value, now: i64) -> Option<Quota> {
    let usage = data.get("_crbyokUsage")?;
    let age = now.checked_sub(usage.get("fetchedAtMs")?.as_i64()?)?;
    if !(0..=900_000).contains(&age) || usage.get("error").is_some_and(|e| !e.is_null() && e != "")
    {
        return None;
    }
    let windows = usage.get("windows")?.as_array()?;
    let mut result: Option<Quota> = None;
    for w in windows {
        if w["aside"] == true {
            continue;
        }
        let reset = match &w["resetsAt"] {
            serde_json::Value::String(s) => chrono::DateTime::parse_from_rfc3339(s)
                .ok()?
                .timestamp_millis(),
            n => {
                let t = n.as_i64()?;
                if t < 1_000_000_000_000 {
                    t.checked_mul(1000)?
                } else {
                    t
                }
            }
        };
        if reset <= now {
            return None;
        }
        let percent = w["remainingPercent"].as_f64().or_else(|| {
            w["usedPercent"]
                .as_f64()
                .or_else(|| w["used"].as_f64())
                .map(|v| 100. - v)
        })?;
        if !(0.0..=100.0).contains(&percent) {
            return None;
        }
        let unit = w["unit"].as_str().unwrap_or("%").to_owned();
        if result.as_ref().is_some_and(|q| q.unit != unit) {
            return None;
        }
        let remaining = percent.round() as u32;
        if result.as_ref().is_none_or(|q| remaining < q.remaining) {
            result = Some(Quota {
                unit,
                remaining,
                reset,
            });
        }
    }
    result
}

#[derive(Clone)]
struct Account {
    id: String,
    limit: Option<u32>,
    available: bool,
    quota: Option<Quota>,
}
#[derive(Clone)]
pub(crate) struct Pool {
    accounts: Vec<Account>,
    ids: Vec<(String, Option<i64>)>,
    pub total: u32,
    pub ready: u32,
    pub retry_seconds: u64,
}
impl Pool {
    pub fn ids(&self) -> Vec<String> {
        self.ids.iter().map(|(id, _)| id.clone()).collect()
    }
    pub fn contains(&self, id: &str) -> bool {
        self.ids.iter().any(|(v, _)| v == id)
    }
    pub fn restrict(&mut self, ids: &[String]) {
        if ids.is_empty() {
            return;
        }
        self.accounts.retain(|a| ids.contains(&a.id));
        self.ids.retain(|(id, _)| ids.contains(id));
        self.total = self.ids.len() as u32;
        self.ready = self.accounts.iter().filter(|a| a.available).count() as u32;
        let now = now_ms();
        self.retry_seconds = self
            .ids
            .iter()
            .filter_map(|(_, t)| *t)
            .filter(|t| *t > now)
            .min()
            .map_or(0, |t| ((t - now) as u64).div_ceil(1000));
    }
    pub fn filter_cooling(&mut self, remaining: impl Fn(&str) -> u64) {
        self.accounts.retain(|a| {
            let seconds = remaining(&a.id);
            if seconds > 0 && (self.retry_seconds == 0 || seconds < self.retry_seconds) {
                self.retry_seconds = seconds;
            }
            seconds == 0
        });
        self.ready = self.accounts.iter().filter(|a| a.available).count() as u32;
    }
    pub fn prioritize(&mut self, mode: RouteStrategy) {
        use RouteStrategy::*;
        if !matches!(
            mode,
            Quota | Usage | Pace | PaceDrain | Expiring | FreeCheap
        ) || self.quota().is_none()
        {
            return;
        }
        let now = now_ms();
        self.accounts.sort_by_key(|a| {
            a.quota.as_ref().map_or((true, i64::MAX), |q| {
                let left = i64::from(q.remaining);
                match mode {
                    Quota => (left < 10, if left >= 10 { q.reset } else { -left }),
                    Pace | PaceDrain => (
                        false,
                        -(left * 1_000_000_000 / q.reset.saturating_sub(now).max(1)),
                    ),
                    Expiring | FreeCheap => (false, q.reset),
                    _ => (false, -left),
                }
            })
        });
    }
    pub fn reason(&self) -> &'static str {
        if self.total == 0 {
            "no_account"
        } else if self.accounts.is_empty() {
            if self.retry_seconds > 0 {
                "cooldown"
            } else {
                "invalid_account"
            }
        } else if self.ready == 0 {
            "busy"
        } else {
            "ready"
        }
    }
    pub fn quota(&self) -> Option<&Quota> {
        let ready: Vec<_> = self
            .accounts
            .iter()
            .filter(|a| a.available)
            .map(|a| a.quota.as_ref())
            .collect::<Option<_>>()?;
        let first = ready.first()?;
        if ready.iter().any(|q| q.unit != first.unit) {
            return None;
        }
        Some(*first)
    }
    pub fn acquire(
        &self,
        registry: &PluginRegistry,
        pinned: Option<&str>,
        excluded: &HashSet<String>,
        preferred: Option<&str>,
        rank: impl Fn(&str) -> u64,
    ) -> Option<(String, ResourceSlotGuard)> {
        let mut accounts: Vec<_> = self
            .accounts
            .iter()
            .filter(|a| pinned.is_none_or(|id| id == a.id) && !excluded.contains(&a.id))
            .collect();
        if let Some(id) = preferred {
            accounts.sort_by_key(|a| a.id != id);
        }
        accounts.sort_by_cached_key(|a| rank(&a.id));
        accounts.into_iter().find_map(|a| {
            registry
                .slots()
                .try_acquire(&a.id, a.limit)
                .map(|guard| (a.id.clone(), guard))
        })
    }
}

pub(crate) struct RoutePlugin {
    pub model: PluginModelDescriptor,
    pub source: String,
    pub destination: String,
    pub pool: Option<Pool>,
}

impl PluginRegistry {
    fn route_pool(&self, records: &[ResourceRecord], default: Option<u32>) -> Pool {
        let now = now_ms();
        let mut accounts = vec![];
        let mut retry = None;
        let mut ready = 0;
        for r in records {
            if !r.state.is_ready(now) {
                if let ResourceState::Cooling {
                    retry_at_ms: Some(at),
                    ..
                } = r.state
                {
                    retry = Some(retry.map_or(at, |v: i64| v.min(at)));
                }
                continue;
            }
            let limit = effective_concurrency(r, default);
            let available = limit.is_none_or(|cap| self.slots().count(&r.id) < cap);
            ready += u32::from(available);
            accounts.push((
                !r.preferred,
                Account {
                    id: r.id.clone(),
                    available,
                    limit,
                    quota: quota(&r.private_data, now),
                },
            ));
        }
        accounts.sort_by_key(|(other, _)| *other);
        Pool {
            ids: records
                .iter()
                .map(|r| {
                    (
                        r.id.clone(),
                        match r.state {
                            ResourceState::Cooling { retry_at_ms, .. } => retry_at_ms,
                            _ => None,
                        },
                    )
                })
                .collect(),
            accounts: accounts.into_iter().map(|(_, a)| a).collect(),
            total: records.len() as u32,
            ready,
            retry_seconds: retry.map_or(0, |at| (at.saturating_sub(now) as u64).div_ceil(1000)),
        }
    }

    pub(crate) async fn route_models(&self, ids: &HashSet<&str>) -> Result<Vec<RoutePlugin>> {
        let Ok(exe) = self.executable() else {
            return Ok(vec![]);
        };
        let mut out = vec![];
        for entry in self.entries(&exe).await {
            let id = &entry.manifest.id;
            if !ids
                .iter()
                .any(|v| super::parse_model_id(v).is_some_and(|(p, _, _)| p == id))
                || entry.load_error.is_some()
            {
                continue;
            }
            let settings = self.state().plugin_settings(id).await?;
            if !settings.enabled {
                continue;
            }
            let Ok(bytes) = tokio::fs::read(&entry.entry).await else {
                continue;
            };
            let source = format!("{:?} · {} {}", entry.source, id, entry.manifest.version);
            let mut digest = Sha256::new();
            digest.update(serde_json::to_vec(&(
                &source,
                &entry.manifest.permissions.network,
            ))?);
            digest.update(bytes);
            for provider in &entry.definition.providers {
                let pool = match &provider.resource_type {
                    Some(kind) => {
                        let default = self.find_resource(&entry, kind)?.default_max_concurrency;
                        Some(self.route_pool(&self.state().resources(id, kind).await?, default))
                    }
                    None => None,
                };
                for m in self
                    .state()
                    .models(id, &provider.id)
                    .await?
                    .into_iter()
                    .filter(|m| m.enabled && !m.image_generation)
                {
                    let model = PluginModelDescriptor::new(
                        id,
                        settings.effective_name(&entry.manifest.name),
                        &entry.icon,
                        provider,
                        &m,
                        settings.enabled_clients.clone(),
                    );
                    if !ids.contains(model.id.as_str()) {
                        continue;
                    }
                    let mut hash = digest.clone();
                    hash.update(serde_json::to_vec(&(
                        &model.id,
                        &model.provider_type,
                        &provider.resource_type,
                    ))?);
                    out.push(RoutePlugin {
                        source: source.clone(),
                        destination: hex::encode(hash.finalize()),
                        model,
                        pool: pool.clone(),
                    });
                }
            }
        }
        Ok(out)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn quota_requires_fresh_compatible_windows() {
        let now = 1_800_000_000_000;
        let mut data = serde_json::json!({"_crbyokUsage":{"fetchedAtMs":now,"windows":[{"usedPercent":40,"resetsAt":now+1000},{"remainingPercent":15,"resetsAt":now+2000}]}});
        assert_eq!(quota(&data, now).unwrap().remaining, 15);
        assert!(quota(&data, now + 901_000).is_none());
        data["_crbyokUsage"]["windows"][1]["unit"] = "credits".into();
        assert!(quota(&data, now).is_none());
    }
}
