//! Priority write actor serializing SQLite mutations.
//!
//! All mutating SQLite operations acquire a `WritePermit` from this actor so
//! only one write transaction runs at a time, while interactive state commits
//! (`WritePriority::High`: checkpoints, runs, leases, tool rounds, models,
//! settings) preempt background telemetry and maintenance (`WritePriority::Low`:
//! call logs, traces, GC, prune, compaction, bulk import). A bounded
//! consecutive-high quota prevents low-priority work from starving forever.
#[cfg(test)]
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;

use tokio::sync::{mpsc, oneshot};

/// Relative urgency of a SQLite write transaction.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum WritePriority {
    /// Interactive state: checkpoints, runs, leases, tool rounds, config/models.
    High,
    /// Background/telemetry: call logs, traces, GC, prune, maintenance, bulk import.
    Low,
}

/// After this many consecutive high-priority grants, one waiting low-priority
/// writer is admitted so telemetry and GC cannot starve indefinitely.
const MAX_CONSECUTIVE_HIGH: usize = 8;
const QUEUE_CAPACITY: usize = 256;

struct WriteRequest {
    grant: oneshot::Sender<WritePermit>,
}

/// Exclusive write slot granted by the write actor.
///
/// Dropping the permit (whether on normal completion, early return, future
/// cancellation, or panic unwind) immediately releases the actor to dispatch
/// the next highest-priority waiter.
#[must_use]
pub(crate) struct WritePermit {
    _release: oneshot::Sender<()>,
}

/// Handle to the dedicated priority write actor.
#[derive(Clone)]
pub(crate) struct WriteCoordinator {
    inner: Arc<WriteCoordinatorInner>,
}

struct WriteCoordinatorInner {
    high_tx: mpsc::Sender<WriteRequest>,
    low_tx: mpsc::Sender<WriteRequest>,
    #[cfg(test)]
    stats: Arc<WriteActorStats>,
}

#[cfg(test)]
#[derive(Default)]
struct WriteActorStats {
    high_grants: AtomicU64,
    low_grants: AtomicU64,
}

impl WriteCoordinator {
    /// Spawns a dedicated priority write actor on the current Tokio runtime.
    pub(crate) fn spawn() -> Self {
        let (high_tx, high_rx) = mpsc::channel(QUEUE_CAPACITY);
        let (low_tx, low_rx) = mpsc::channel(QUEUE_CAPACITY);
        #[cfg(test)]
        let stats = Arc::new(WriteActorStats::default());
        #[cfg(test)]
        tokio::spawn(run_write_actor(high_rx, low_rx, Arc::clone(&stats)));
        #[cfg(not(test))]
        tokio::spawn(run_write_actor(high_rx, low_rx));
        Self {
            inner: Arc::new(WriteCoordinatorInner {
                high_tx,
                low_tx,
                #[cfg(test)]
                stats,
            }),
        }
    }

    /// Acquires a high-priority write permit (interactive state & config).
    pub(crate) async fn lock(&self) -> WritePermit {
        self.acquire(WritePriority::High).await
    }

    /// Acquires a low-priority write permit (telemetry, GC, maintenance, bulk import).
    pub(crate) async fn lock_low(&self) -> WritePermit {
        self.acquire(WritePriority::Low).await
    }

    pub(crate) async fn acquire(&self, priority: WritePriority) -> WritePermit {
        let started = std::time::Instant::now();
        let (grant_tx, grant_rx) = oneshot::channel();
        let tx = match priority {
            WritePriority::High => &self.inner.high_tx,
            WritePriority::Low => &self.inner.low_tx,
        };
        tx.send(WriteRequest { grant: grant_tx })
            .await
            .expect("storage write actor stopped unexpectedly while coordinator is alive");
        let permit = grant_rx
            .await
            .expect("storage write actor dropped grant before dispatching permit");
        tracing::trace!(
            ?priority,
            wait_us = started.elapsed().as_micros() as u64,
            queued = QUEUE_CAPACITY - tx.capacity(),
            "storage write permit"
        );
        permit
    }

    #[cfg(test)]
    fn grant_counts(&self) -> (u64, u64) {
        (
            self.inner.stats.high_grants.load(Ordering::Relaxed),
            self.inner.stats.low_grants.load(Ordering::Relaxed),
        )
    }
}

async fn recv_prioritized(
    high_rx: &mut mpsc::Receiver<WriteRequest>,
    low_rx: &mut mpsc::Receiver<WriteRequest>,
) -> Option<(WritePriority, WriteRequest)> {
    // Fast-path drain of already-queued high-priority work before polling low.
    if let Ok(req) = high_rx.try_recv() {
        return Some((WritePriority::High, req));
    }
    tokio::select! {
        biased;
        maybe_high = high_rx.recv() => match maybe_high {
            Some(req) => Some((WritePriority::High, req)),
            None => low_rx.recv().await.map(|req| (WritePriority::Low, req)),
        },
        maybe_low = low_rx.recv() => match maybe_low {
            Some(req) => Some((WritePriority::Low, req)),
            None => high_rx.recv().await.map(|req| (WritePriority::High, req)),
        },
    }
}

async fn run_write_actor(
    mut high_rx: mpsc::Receiver<WriteRequest>,
    mut low_rx: mpsc::Receiver<WriteRequest>,
    #[cfg(test)] stats: Arc<WriteActorStats>,
) {
    let mut consecutive_high = 0usize;
    loop {
        let next = if consecutive_high >= MAX_CONSECUTIVE_HIGH {
            match low_rx.try_recv() {
                Ok(req) => {
                    consecutive_high = 0;
                    Some((WritePriority::Low, req))
                }
                Err(_) => recv_prioritized(&mut high_rx, &mut low_rx).await,
            }
        } else {
            recv_prioritized(&mut high_rx, &mut low_rx).await
        };

        let Some((priority, request)) = next else {
            break;
        };
        if request.grant.is_closed() {
            continue;
        }
        let (release_tx, release_rx) = oneshot::channel();
        if request
            .grant
            .send(WritePermit {
                _release: release_tx,
            })
            .is_ok()
        {
            match priority {
                WritePriority::High => {
                    consecutive_high += 1;
                    #[cfg(test)]
                    stats.high_grants.fetch_add(1, Ordering::Relaxed);
                }
                WritePriority::Low => {
                    consecutive_high = 0;
                    #[cfg(test)]
                    stats.low_grants.fetch_add(1, Ordering::Relaxed);
                }
            }
            let _ = release_rx.await;
        }
    }
}

#[cfg(test)]
mod tests {
    use std::sync::{Arc, Mutex as StdMutex};

    use tokio::time::{sleep, Duration};

    use super::{WriteCoordinator, MAX_CONSECUTIVE_HIGH};

    #[tokio::test]
    async fn high_priority_writes_preempt_queued_low_priority_writes() {
        let coordinator = WriteCoordinator::spawn();
        let order = Arc::new(StdMutex::new(Vec::<&'static str>::new()));

        let initial_permit = coordinator.lock().await;

        let mut handles = Vec::new();
        for label in ["low-1", "low-2", "low-3"] {
            let c = coordinator.clone();
            let o = Arc::clone(&order);
            handles.push(tokio::spawn(async move {
                let _permit = c.lock_low().await;
                o.lock().unwrap().push(label);
            }));
        }
        sleep(Duration::from_millis(15)).await;

        for label in ["high-1", "high-2"] {
            let c = coordinator.clone();
            let o = Arc::clone(&order);
            handles.push(tokio::spawn(async move {
                let _permit = c.lock().await;
                o.lock().unwrap().push(label);
            }));
        }
        sleep(Duration::from_millis(15)).await;

        drop(initial_permit);
        for handle in handles {
            handle.await.unwrap();
        }

        let recorded = order.lock().unwrap().clone();
        assert_eq!(recorded.len(), 5);
        assert!(recorded[0].starts_with("high-"), "got {recorded:?}");
        assert!(recorded[1].starts_with("high-"), "got {recorded:?}");
        assert!(recorded[2].starts_with("low-"), "got {recorded:?}");
        assert_eq!(coordinator.grant_counts(), (3, 3));
    }

    #[tokio::test]
    async fn starvation_guard_admits_low_priority_after_high_quota() {
        let coordinator = WriteCoordinator::spawn();
        let order = Arc::new(StdMutex::new(Vec::<&'static str>::new()));

        let initial_permit = coordinator.lock().await;

        let c_low = coordinator.clone();
        let o_low = Arc::clone(&order);
        let low_handle = tokio::spawn(async move {
            let _permit = c_low.lock_low().await;
            o_low.lock().unwrap().push("low");
        });
        sleep(Duration::from_millis(10)).await;

        let mut high_handles = Vec::new();
        for _ in 0..(MAX_CONSECUTIVE_HIGH + 4) {
            let c = coordinator.clone();
            let o = Arc::clone(&order);
            high_handles.push(tokio::spawn(async move {
                let _permit = c.lock().await;
                o.lock().unwrap().push("high");
            }));
        }
        sleep(Duration::from_millis(20)).await;

        drop(initial_permit);
        low_handle.await.unwrap();
        for h in high_handles {
            h.await.unwrap();
        }

        let recorded = order.lock().unwrap().clone();
        let low_index = recorded.iter().position(|entry| *entry == "low").unwrap();
        assert!(
            low_index < MAX_CONSECUTIVE_HIGH,
            "low priority should not wait behind all {} high writes; order={recorded:?}",
            MAX_CONSECUTIVE_HIGH + 4
        );
    }

    #[tokio::test]
    async fn cancelled_waiter_does_not_block_subsequent_writes() {
        let coordinator = WriteCoordinator::spawn();
        let initial_permit = coordinator.lock().await;

        let c_cancel = coordinator.clone();
        let cancelled = tokio::spawn(async move {
            let _permit = c_cancel.lock().await;
        });
        sleep(Duration::from_millis(10)).await;
        cancelled.abort();
        let _ = cancelled.await;

        let c_next = coordinator.clone();
        let next = tokio::spawn(async move {
            let _permit = c_next.lock_low().await;
        });

        drop(initial_permit);
        tokio::time::timeout(Duration::from_secs(2), next)
            .await
            .expect("write actor stalled after cancelled waiter")
            .unwrap();
    }
}
