//! Owns every long-lived task so shutdown joins them in one place.

use std::time::Duration;

use tokio::task::JoinHandle;
use tokio_util::sync::CancellationToken;

struct SupervisedTask {
    name: &'static str,
    handle: JoinHandle<()>,
}

/// Supervises the embedded backend. Nothing long-lived is detached: exit
/// cancels the shared token and joins every task here.
pub(crate) struct Supervisor {
    shutdown: CancellationToken,
    tasks: Vec<SupervisedTask>,
}

impl Supervisor {
    pub(crate) fn new() -> Self {
        Self {
            shutdown: CancellationToken::new(),
            tasks: Vec::new(),
        }
    }

    pub(crate) fn shutdown_token(&self) -> CancellationToken {
        self.shutdown.clone()
    }

    pub(crate) fn supervise(&mut self, name: &'static str, handle: JoinHandle<()>) {
        self.tasks.push(SupervisedTask { name, handle });
    }

    /// Cancels every task and waits for them, bounded by `grace`. Names that
    /// failed or overran the deadline are returned for logging.
    pub(crate) async fn shutdown(mut self, grace: Duration) -> Vec<&'static str> {
        self.shutdown.cancel();
        let mut problems = Vec::new();
        for task in self.tasks.drain(..) {
            match tokio::time::timeout(grace, task.handle).await {
                Ok(Ok(())) => {}
                Ok(Err(error)) => {
                    tracing::error!(task = task.name, %error, "supervised task failed");
                    problems.push(task.name);
                }
                Err(_) => {
                    tracing::warn!(
                        task = task.name,
                        "supervised task exceeded the shutdown grace"
                    );
                    problems.push(task.name);
                }
            }
        }
        problems
    }
}

#[cfg(test)]
mod tests {
    use std::sync::{
        atomic::{AtomicBool, Ordering},
        Arc,
    };

    use super::*;

    #[tokio::test]
    async fn shutdown_cancels_and_joins_every_task() {
        let mut supervisor = Supervisor::new();
        let stopped = Arc::new(AtomicBool::new(false));
        let token = supervisor.shutdown_token();
        let flag = stopped.clone();
        supervisor.supervise(
            "worker",
            tokio::spawn(async move {
                token.cancelled().await;
                flag.store(true, Ordering::SeqCst);
            }),
        );

        let problems = supervisor.shutdown(Duration::from_secs(1)).await;

        assert!(problems.is_empty(), "{problems:?}");
        assert!(stopped.load(Ordering::SeqCst));
    }

    #[tokio::test]
    async fn shutdown_reports_tasks_that_overrun_the_grace() {
        let mut supervisor = Supervisor::new();
        supervisor.supervise(
            "stuck",
            tokio::spawn(async {
                tokio::time::sleep(Duration::from_secs(30)).await;
            }),
        );

        let problems = supervisor.shutdown(Duration::from_millis(50)).await;

        assert_eq!(problems, vec!["stuck"]);
    }
}
