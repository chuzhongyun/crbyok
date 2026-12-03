//! Supervises long-lived tasks so shutdown has one owner and a bounded join.
//!
//! Tokio tasks are detached by default: dropping the `JoinHandle` keeps the
//! task running, and a panic disappears silently. Long-lived work (transport
//! actors, retention, trace writers, plugin supervisors) is registered here so
//! the process can cancel it, observe panics, and wait for a deterministic
//! shutdown instead of relying on runtime drop.

use std::{future::Future, sync::Arc, time::Duration};

use tokio::task::JoinHandle;
use tokio_util::sync::CancellationToken;

#[derive(Clone)]
pub struct TaskGroup {
    inner: Arc<Inner>,
}

struct Inner {
    name: &'static str,
    cancellation: CancellationToken,
    tasks: parking_lot::Mutex<Vec<SupervisedTask>>,
}

struct SupervisedTask {
    label: String,
    handle: JoinHandle<()>,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct TaskReport {
    /// Tasks that finished before the shutdown timeout.
    pub joined: usize,
    /// Tasks still running at the timeout; they were aborted.
    pub aborted: usize,
    /// Tasks that ended with a panic or a cancellation.
    pub failed: usize,
}

impl TaskGroup {
    pub fn new(name: &'static str) -> Self {
        Self {
            inner: Arc::new(Inner {
                name,
                cancellation: CancellationToken::new(),
                tasks: parking_lot::Mutex::new(Vec::new()),
            }),
        }
    }

    pub fn name(&self) -> &'static str {
        self.inner.name
    }

    /// Cancellation token every supervised task should observe.
    pub fn cancellation(&self) -> CancellationToken {
        self.inner.cancellation.clone()
    }

    /// Registers one task. Finished handles are pruned on every spawn so the
    /// list tracks live work rather than process history.
    pub fn spawn<F>(&self, label: impl Into<String>, future: F)
    where
        F: Future<Output = ()> + Send + 'static,
    {
        let label = label.into();
        let mut tasks = self.inner.tasks.lock();
        tasks.retain(|task| !task.handle.is_finished());
        let handle = tokio::spawn(future);
        tasks.push(SupervisedTask { label, handle });
    }

    /// Number of live supervised tasks, after pruning finished handles.
    pub fn live(&self) -> usize {
        let mut tasks = self.inner.tasks.lock();
        tasks.retain(|task| !task.handle.is_finished());
        tasks.len()
    }

    pub fn cancel(&self) {
        self.inner.cancellation.cancel();
    }

    /// Cancels the group, joins what finishes before `timeout`, then aborts the
    /// rest. The timeout is global, not per task, so shutdown stays bounded.
    pub async fn shutdown(&self, timeout: Duration) -> TaskReport {
        self.cancel();
        let tasks = {
            let mut tasks = self.inner.tasks.lock();
            std::mem::take(&mut *tasks)
        };
        let mut report = TaskReport::default();
        let deadline = tokio::time::Instant::now() + timeout;
        for SupervisedTask { label, mut handle } in tasks {
            let remaining = deadline.saturating_duration_since(tokio::time::Instant::now());
            match tokio::time::timeout(remaining, &mut handle).await {
                Ok(Ok(())) => report.joined += 1,
                Ok(Err(error)) => {
                    report.joined += 1;
                    report.failed += 1;
                    tracing::error!(
                        group = self.inner.name,
                        task = %label,
                        %error,
                        "supervised task ended unexpectedly"
                    );
                }
                Err(_) => {
                    report.aborted += 1;
                    handle.abort();
                    let _ = handle.await;
                    tracing::warn!(
                        group = self.inner.name,
                        task = %label,
                        "supervised task did not stop before the shutdown timeout; aborted"
                    );
                }
            }
        }
        report
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn shutdown_cancels_and_joins_cooperative_tasks() {
        let group = TaskGroup::new("test");
        let cancellation = group.cancellation();
        let (observed, mut receiver) = tokio::sync::mpsc::channel(1);
        group.spawn("cooperative", async move {
            cancellation.cancelled().await;
            let _ = observed.send(()).await;
        });

        let report = group.shutdown(Duration::from_secs(5)).await;

        assert_eq!(
            report,
            TaskReport {
                joined: 1,
                aborted: 0,
                failed: 0
            }
        );
        receiver.recv().await.expect("task observed cancellation");
        assert_eq!(group.live(), 0);
    }

    #[tokio::test]
    async fn shutdown_aborts_a_task_that_ignores_cancellation() {
        let group = TaskGroup::new("test");
        group.spawn("stuck", std::future::pending::<()>());

        let report = group.shutdown(Duration::from_millis(20)).await;

        assert_eq!(
            report,
            TaskReport {
                joined: 0,
                aborted: 1,
                failed: 0
            }
        );
        assert_eq!(group.live(), 0);
    }

    #[tokio::test]
    async fn shutdown_reports_a_panicked_task() {
        let group = TaskGroup::new("test");
        group.spawn("panics", async { panic!("panic inside a supervised task") });

        let report = group.shutdown(Duration::from_secs(5)).await;

        assert_eq!(
            report,
            TaskReport {
                joined: 1,
                aborted: 0,
                failed: 1
            }
        );
    }

    #[tokio::test]
    async fn finished_tasks_do_not_count_as_live() {
        let group = TaskGroup::new("test");
        group.spawn("finishes", async {});
        tokio::task::yield_now().await;

        assert_eq!(group.live(), 0);
    }
}
