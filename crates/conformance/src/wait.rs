//! Bounded polling.

use std::time::Duration;

use tokio::time::{Instant, sleep, timeout};

use crate::model::Stop;

/// The longest a test instance may declare for `settleSeconds`.
const TEST_INSTANCE_MAX_SECONDS: u64 = 60;
/// Ends a wait whatever the gateway declares and however slowly it answers.
const CEILING: Duration = Duration::from_secs(90);
/// The gateway is not polled faster than this.
const MIN_INTERVAL: Duration = Duration::from_millis(100);

pub(crate) fn bound(declared_seconds: u64) -> Duration {
    Duration::from_secs(declared_seconds.min(TEST_INSTANCE_MAX_SECONDS))
}

/// The last probe is made when the bound has passed, so a value that arrives on time is seen.
pub(crate) async fn poll<T>(
    bound: Duration,
    interval: Duration,
    mut probe: impl AsyncFnMut() -> Result<Option<T>, Stop>,
) -> Result<Option<T>, Stop> {
    let interval = interval.max(MIN_INTERVAL);
    let polling = async {
        let deadline = Instant::now() + bound;
        loop {
            if let Some(value) = probe().await? {
                return Ok(Some(value));
            }
            let left = deadline.saturating_duration_since(Instant::now());
            if left.is_zero() {
                return Ok(None);
            }
            sleep(interval.min(left)).await;
        }
    };
    timeout(CEILING, polling)
        .await
        .unwrap_or_else(|_| Err(Stop::errored("the wait passed the runner's ceiling")))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::StopKind;

    /// How often the probe ran and how long the wait took, on tokio's paused clock.
    async fn never(bound: Duration, interval: Duration) -> (u32, Duration) {
        let started = Instant::now();
        let mut probes = 0;
        let got = poll(bound, interval, async || {
            probes += 1;
            Ok(None::<()>)
        })
        .await;
        assert!(matches!(got, Ok(None)));
        (probes, started.elapsed())
    }

    #[test]
    fn the_bound_is_what_was_declared_up_to_the_test_instance_maximum() {
        assert_eq!(bound(5), Duration::from_secs(5));
        assert_eq!(bound(60), Duration::from_secs(60));
        assert_eq!(bound(61), Duration::from_secs(60));
        assert_eq!(bound(u64::MAX), Duration::from_secs(60));
    }

    #[tokio::test(flavor = "current_thread", start_paused = true)]
    async fn it_probes_at_the_interval_and_once_more_at_the_bound() {
        let second = Duration::from_secs(1);
        let (probes, took) = never(Duration::from_millis(2500), second).await;
        assert_eq!(probes, 4);
        assert_eq!(took, Duration::from_millis(2500));
    }

    #[tokio::test(flavor = "current_thread", start_paused = true)]
    async fn a_shorter_interval_than_the_floor_is_raised_to_it() {
        let (probes, _) = never(Duration::from_secs(1), Duration::ZERO).await;
        assert_eq!(probes, 11);
    }

    #[tokio::test(flavor = "current_thread", start_paused = true)]
    async fn a_probe_that_hangs_is_ended_by_the_ceiling_as_errored() {
        let started = Instant::now();
        let got = poll(bound(5), MIN_INTERVAL, async || {
            sleep(Duration::from_secs(600)).await;
            Ok(Some(()))
        })
        .await;
        assert_eq!(got.err().map(|s| s.kind), Some(StopKind::Errored));
        assert_eq!(started.elapsed(), CEILING);
    }
}
