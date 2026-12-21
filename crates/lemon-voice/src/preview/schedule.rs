//! When to upload or fetch a stream preview next: every second until the
//! first one comes through, giving up on that after ten tries, then at a slow
//! refresh.

use std::time::Duration;

const RETRY: Duration = Duration::from_secs(1);
const FIRST_ATTEMPTS: u32 = 10;

#[derive(Debug)]
pub struct PreviewSchedule {
    refresh: Duration,
    /// Spreads the refreshes of many clients by up to this much either way.
    jitter: Duration,
    phase: Phase,
}

#[derive(Debug, PartialEq)]
enum Phase {
    Starting { misses: u32 },
    Refreshing,
}

impl PreviewSchedule {
    pub fn new(refresh: Duration, jitter: Duration) -> Self {
        Self {
            refresh,
            jitter,
            phase: Phase::Starting { misses: 0 },
        }
    }

    /// `succeeded` tells whether the last attempt came through.
    pub fn next_delay(&mut self, succeeded: bool) -> Duration {
        if let Phase::Starting { misses } = &mut self.phase
            && !succeeded
            && *misses + 1 < FIRST_ATTEMPTS
        {
            *misses += 1;
            return RETRY;
        }
        self.phase = Phase::Refreshing;
        let roll = fastrand::f64() * 2.0 - 1.0;
        Duration::from_secs_f64(self.refresh.as_secs_f64() + self.jitter.as_secs_f64() * roll)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const MINUTE: Duration = Duration::from_secs(60);

    #[test]
    fn retries_every_second_until_the_first_success() {
        let mut schedule = PreviewSchedule::new(MINUTE, Duration::ZERO);
        assert_eq!(schedule.next_delay(false), RETRY);
        assert_eq!(schedule.next_delay(false), RETRY);
        assert_eq!(schedule.next_delay(true), MINUTE);
        assert_eq!(schedule.next_delay(false), MINUTE);
    }

    #[test]
    fn gives_up_retrying_after_ten_attempts() {
        let mut schedule = PreviewSchedule::new(MINUTE, Duration::ZERO);
        let delays: Vec<Duration> = (0..FIRST_ATTEMPTS)
            .map(|_| schedule.next_delay(false))
            .collect();
        assert_eq!(delays[..9], [RETRY; 9]);
        assert_eq!(delays[9], MINUTE);
    }

    #[test]
    fn refreshes_within_the_jitter() {
        let mut schedule = PreviewSchedule::new(MINUTE, Duration::from_secs(10));
        let delays: Vec<Duration> = (0..200).map(|_| schedule.next_delay(true)).collect();
        let range = Duration::from_secs(50)..=Duration::from_secs(70);
        assert!(
            delays.iter().all(|delay| range.contains(delay)),
            "{delays:?}"
        );
        assert!(delays.iter().any(|delay| *delay != delays[0]));
    }
}
