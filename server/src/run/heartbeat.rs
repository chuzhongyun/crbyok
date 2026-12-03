//! Renews the Conversation lease while a Run is live.

use tokio::task::JoinHandle;
use tokio_util::sync::CancellationToken;

use crate::{
    model::RunId,
    storage::{Store, LEASE_HEARTBEAT_INTERVAL},
};

/// Owns the heartbeat task for one claimed Run.
///
/// The guard is created after the claim and dropped when `RunEngine::run`
/// returns, which also covers panics and early client failures. A lease that
/// disappeared under the Run is only logged: the next checkpoint write fails
/// the ownership check, so the Run cannot silently keep writing.
pub(super) struct LeaseHeartbeat {
    cancellation: CancellationToken,
    task: JoinHandle<()>,
}

impl LeaseHeartbeat {
    pub(super) fn start(store: Store, run_id: RunId) -> Self {
        let cancellation = CancellationToken::new();
        let cancel = cancellation.clone();
        let task = tokio::spawn(async move {
            let mut ticker = tokio::time::interval(LEASE_HEARTBEAT_INTERVAL);
            ticker.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
            ticker.tick().await;
            loop {
                tokio::select! {
                    _ = cancel.cancelled() => return,
                    _ = ticker.tick() => match store.heartbeat_lease(&run_id).await {
                        Ok(true) => {}
                        Ok(false) => {
                            tracing::warn!(
                                run_id = %run_id,
                                "Conversation lease is no longer owned by this Run"
                            );
                            return;
                        }
                        Err(error) => {
                            tracing::warn!(run_id = %run_id, %error, "failed to renew Conversation lease");
                        }
                    },
                }
            }
        });
        Self { cancellation, task }
    }
}

impl Drop for LeaseHeartbeat {
    fn drop(&mut self) {
        self.cancellation.cancel();
        self.task.abort();
    }
}
