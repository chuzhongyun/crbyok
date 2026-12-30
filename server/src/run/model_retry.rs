//! Defines retry policy for one logical model call.

use std::time::Duration;

use super::ModelCycleFailure;

pub(super) const MAX_MODEL_RETRIES: u32 = 8;
pub(super) fn delay(
    failure: &ModelCycleFailure,
    retries: u32,
    spent: Duration,
    jitter: u64,
) -> Option<Duration> {
    if !should_retry(failure, retries) {
        return None;
    }
    let base =
        Duration::from_secs(1 << retries.min(4)).max(failure.retry_after.unwrap_or_default());
    if base > Duration::from_secs(30) {
        return None;
    }
    let wait = (base + Duration::from_millis(jitter % 1000)).min(Duration::from_secs(30));
    (spent + wait <= Duration::from_secs(60)).then_some(wait)
}

pub(super) fn should_retry(failure: &ModelCycleFailure, retries: u32) -> bool {
    failure.retryable && retries < MAX_MODEL_RETRIES
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::run::{ModelCycleFailure, RunFailure};

    fn failure(retryable: bool) -> ModelCycleFailure {
        ModelCycleFailure {
            failure: RunFailure::Provider("failed".into()),
            partial_text: String::new(),
            partial_reasoning: String::new(),
            usage: None,
            retryable,
            retry_after: None,
        }
    }

    #[test]
    fn permits_eight_retries_after_the_initial_attempt() {
        let retryable = failure(true);
        for retries in 0..MAX_MODEL_RETRIES {
            assert!(should_retry(&retryable, retries));
        }
        assert!(!should_retry(&retryable, MAX_MODEL_RETRIES));
    }

    #[test]
    fn honors_delay_jitter_and_total_budget() {
        let mut f = failure(true);
        f.retry_after = Some(Duration::from_secs(8));
        let first = delay(&f, 0, Duration::ZERO, 3).unwrap();
        assert!(first >= Duration::from_secs(8));
        assert_ne!(Some(first), delay(&f, 0, Duration::ZERO, 9));
        assert!(delay(&f, 0, Duration::from_secs(55), 0).is_none());
        f.retry_after = Some(Duration::from_secs(31));
        assert!(delay(&f, 0, Duration::ZERO, 0).is_none());
    }

    #[test]
    fn terminal_failures_never_retry() {
        assert!(!should_retry(&failure(false), 0));
    }
}
