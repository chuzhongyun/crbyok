//! Schedules plugin resource selection, preferred routing, and per-account concurrency slots.
use std::{collections::HashMap, sync::Arc};

use tokio_util::sync::CancellationToken;

use super::state::{now_ms, PluginStateStore, ResourceRecord};
use crate::{Error, Result};

pub(crate) struct ResourceSlotTracker {
    in_flight: parking_lot::Mutex<HashMap<String, u32>>,
    notify: tokio::sync::Notify,
}

impl ResourceSlotTracker {
    pub(crate) fn new() -> Self {
        Self {
            in_flight: parking_lot::Mutex::new(HashMap::new()),
            notify: tokio::sync::Notify::new(),
        }
    }

    pub(crate) fn count(&self, resource_id: &str) -> u32 {
        self.in_flight.lock().get(resource_id).copied().unwrap_or(0)
    }

    pub(crate) fn try_acquire(
        self: &Arc<Self>,
        resource_id: &str,
        limit: Option<u32>,
    ) -> Option<ResourceSlotGuard> {
        let mut counts = self.in_flight.lock();
        let current = counts.get(resource_id).copied().unwrap_or(0);
        if limit.is_some_and(|cap| current >= cap) {
            return None;
        }
        counts.insert(resource_id.to_owned(), current.saturating_add(1));
        Some(ResourceSlotGuard {
            tracker: Arc::clone(self),
            resource_id: resource_id.to_owned(),
        })
    }
}

pub(crate) struct ResourceSlotGuard {
    tracker: Arc<ResourceSlotTracker>,
    resource_id: String,
}

impl Drop for ResourceSlotGuard {
    fn drop(&mut self) {
        let mut counts = self.tracker.in_flight.lock();
        if let Some(current) = counts.get_mut(&self.resource_id) {
            if *current <= 1 {
                counts.remove(&self.resource_id);
            } else {
                *current -= 1;
            }
        }
        drop(counts);
        self.tracker.notify.notify_waiters();
    }
}

pub(crate) fn effective_concurrency(
    record: &ResourceRecord,
    default_limit: Option<u32>,
) -> Option<u32> {
    match record.max_concurrency {
        Some(0) => None,
        Some(limit) => Some(limit),
        None => default_limit.filter(|&limit| limit > 0),
    }
}

pub(crate) fn prioritized_records(records: &[ResourceRecord], now: i64) -> Vec<ResourceRecord> {
    let mut ready_preferred = Vec::new();
    let mut ready_other = Vec::new();
    for record in records {
        if record.state.is_ready(now) {
            if record.preferred {
                ready_preferred.push(record.clone());
            } else {
                ready_other.push(record.clone());
            }
        }
    }
    ready_preferred.extend(ready_other);
    if !ready_preferred.is_empty() {
        return ready_preferred;
    }
    let mut fallback = Vec::new();
    if let Some(preferred) = records.iter().find(|record| record.preferred) {
        fallback.push(preferred.clone());
    }
    for record in records {
        if !record.preferred {
            fallback.push(record.clone());
        }
    }
    fallback
}

/// 选择策略：优先首选且可用资源，其次按创建顺序取可用资源；冷却到期视为可用。
pub(crate) async fn select_resource(
    state: &PluginStateStore,
    plugin_id: &str,
    resource_type: &str,
) -> Result<ResourceRecord> {
    let records = state.resources(plugin_id, resource_type).await?;
    if records.is_empty() {
        return Err(Error::Provider(format!(
            "plugin '{plugin_id}' has no '{resource_type}' resource; add one first"
        )));
    }
    let candidates = prioritized_records(&records, now_ms());
    candidates
        .into_iter()
        .next()
        .ok_or_else(|| Error::Provider("no plugin resource is available".into()))
}

/// 按首选优先获取可用并发槽；主号满并发自动溢出下一可用号，全满则可取消等待。
pub(crate) async fn acquire_slot(
    state: &PluginStateStore,
    slots: &Arc<ResourceSlotTracker>,
    plugin_id: &str,
    resource_type: &str,
    default_max_concurrency: Option<u32>,
    cancellation: &CancellationToken,
) -> Result<(ResourceRecord, ResourceSlotGuard)> {
    loop {
        let notified = slots.notify.notified();
        tokio::pin!(notified);
        notified.as_mut().enable();

        let records = state.resources(plugin_id, resource_type).await?;
        if records.is_empty() {
            return Err(Error::Provider(format!(
                "plugin '{plugin_id}' has no '{resource_type}' resource; add one first"
            )));
        }
        let candidates = prioritized_records(&records, now_ms());
        for record in candidates {
            let limit = effective_concurrency(&record, default_max_concurrency);
            if let Some(guard) = slots.try_acquire(&record.id, limit) {
                return Ok((record, guard));
            }
        }
        tokio::select! {
            _ = cancellation.cancelled() => return Err(Error::Cancelled),
            _ = notified => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::plugin::{
        data::PluginDataStore,
        state::{ResourceConcurrencySetting, ResourceDraft, ResourceState},
    };

    fn make_record(id: &str, preferred: bool, max_concurrency: Option<u32>) -> ResourceRecord {
        ResourceRecord {
            id: id.to_owned(),
            key: id.to_owned(),
            private_data: serde_json::json!({}),
            state: ResourceState::Ready,
            preferred,
            max_concurrency,
            created_at_ms: 1,
            updated_at_ms: 1,
        }
    }

    #[test]
    fn effective_concurrency_respects_override_and_inherit() {
        assert_eq!(
            effective_concurrency(&make_record("a", false, None), Some(4)),
            Some(4)
        );
        assert_eq!(
            effective_concurrency(&make_record("a", false, Some(0)), Some(4)),
            None
        );
        assert_eq!(
            effective_concurrency(&make_record("a", false, Some(2)), Some(4)),
            Some(2)
        );
        assert_eq!(
            effective_concurrency(&make_record("a", false, None), None),
            None
        );
    }

    #[test]
    fn cooling_resource_skipped_until_expiry_then_recovers() {
        let mut preferred_cooling = make_record("pref", true, None);
        preferred_cooling.state = ResourceState::Cooling {
            retry_at_ms: Some(1_000),
            message: Some("429".into()),
        };
        let ready_other = make_record("other", false, None);
        let invalid = ResourceRecord {
            state: ResourceState::Invalid {
                message: Some("expired".into()),
            },
            ..make_record("bad", false, None)
        };
        let records = vec![preferred_cooling, ready_other, invalid];

        let before = prioritized_records(&records, 500);
        assert_eq!(before.len(), 1);
        assert_eq!(before[0].id, "other");

        let after = prioritized_records(&records, 1_000);
        assert_eq!(after.len(), 2);
        assert_eq!(after[0].id, "pref");
        assert_eq!(after[1].id, "other");
    }

    #[tokio::test]
    async fn spills_over_from_preferred_and_wakes_or_cancels() {
        let temp = tempfile::tempdir().unwrap();
        let data = PluginDataStore::for_test(temp.path().to_path_buf()).unwrap();
        let state = PluginStateStore::new(data);
        state
            .upsert_resources(
                "demo",
                "account",
                vec![
                    ResourceDraft {
                        key: "acct-a".into(),
                        private_data: serde_json::json!({}),
                        state: None,
                    },
                    ResourceDraft {
                        key: "acct-b".into(),
                        private_data: serde_json::json!({}),
                        state: None,
                    },
                ],
            )
            .await
            .unwrap();
        let records = state.resources("demo", "account").await.unwrap();
        let first = records
            .iter()
            .find(|r| r.key == "acct-a")
            .unwrap()
            .id
            .clone();
        let second = records
            .iter()
            .find(|r| r.key == "acct-b")
            .unwrap()
            .id
            .clone();
        state
            .update_resource_settings(
                "demo",
                "account",
                &second,
                Some(true),
                Some(ResourceConcurrencySetting::Custom(1)),
            )
            .await
            .unwrap();
        state
            .update_resource_settings(
                "demo",
                "account",
                &first,
                None,
                Some(ResourceConcurrencySetting::Custom(1)),
            )
            .await
            .unwrap();

        let slots = Arc::new(ResourceSlotTracker::new());
        let cancel = CancellationToken::new();

        // First acquire picks preferred account (acct-b).
        let (r1, g1) = acquire_slot(&state, &slots, "demo", "account", Some(4), &cancel)
            .await
            .unwrap();
        assert_eq!(r1.key, "acct-b");
        assert_eq!(slots.count(&r1.id), 1);

        // Second acquire spills over to acct-a while acct-b is full.
        let (r2, g2) = acquire_slot(&state, &slots, "demo", "account", Some(4), &cancel)
            .await
            .unwrap();
        assert_eq!(r2.key, "acct-a");
        assert_eq!(slots.count(&r2.id), 1);

        // Third acquire cancels cleanly when all slots are full.
        let cancel3 = CancellationToken::new();
        cancel3.cancel();
        let err = acquire_slot(&state, &slots, "demo", "account", Some(4), &cancel3)
            .await
            .err()
            .unwrap();
        assert!(matches!(err, Error::Cancelled));

        // Dropping preferred guard immediately wakes a waiter and hands out acct-b again.
        let state_bg = state.clone();
        let slots_bg = Arc::clone(&slots);
        let cancel_bg = CancellationToken::new();
        let waiter = tokio::spawn(async move {
            acquire_slot(&state_bg, &slots_bg, "demo", "account", Some(4), &cancel_bg).await
        });
        tokio::task::yield_now().await;
        drop(g1);
        let (r3, g3) = waiter.await.unwrap().unwrap();
        assert_eq!(r3.key, "acct-b");
        drop(g2);
        drop(g3);
        assert_eq!(slots.count(&first), 0);
        assert_eq!(slots.count(&second), 0);
    }
}
