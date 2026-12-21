//! When a new bitrate target is worth a keyframe.
//!
//! The VA-API encoders start a new stream at every bitrate change, so each
//! change costs a keyframe. A screen share rarely fills its target and the
//! uplink estimate wanders with it. Following every tiny swing sends needless
//! keyframes, while ignoring real congestion lets packets queue up and stall
//! video into freeze/fast-forward bursts. So we back off quickly on sustained
//! congestion and climb back cautiously once the link recovers.

use std::time::{Duration, Instant};

/// How long severe congestion (`<= 55%` of configured rate) must hold before dropping.
const SEVERE_CONGESTED_FOR: Duration = Duration::from_millis(250);
/// How long moderate congestion (`<= 85%` of configured rate) must hold before dropping.
const CONGESTED_FOR: Duration = Duration::from_millis(600);
/// How long recovery (`>= 120%` of configured rate) must hold before climbing back up.
const RECOVERED_FOR: Duration = Duration::from_secs(5);

/// Which side of the encoder's rate the target is on.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Side {
    Below,
    Near,
    Above,
}

pub(super) struct RateController {
    ceiling: u64,
    configured: u64,
    side: Side,
    since: Instant,
    severe_since: Option<Instant>,
}

impl RateController {
    pub fn new(configured: u64, now: Instant) -> Self {
        Self {
            ceiling: configured,
            configured,
            side: Side::Near,
            since: now,
            severe_since: None,
        }
    }

    pub(super) fn probe_target(ceiling: u64) -> u64 {
        ceiling.saturating_add(AUDIO_HEADROOM)
    }

    pub(super) fn configured(&self) -> u64 {
        self.configured
    }

    pub(super) fn update(
        &mut self,
        ceiling: u64,
        estimate: Option<u64>,
        now: Instant,
        keyframe_due: bool,
    ) -> Option<u64> {
        // A user retune can bypass the congestion timers like a scheduled keyframe.
        let changed = std::mem::replace(&mut self.ceiling, ceiling) != ceiling;
        self.retarget(
            video_bitrate(ceiling, estimate),
            now,
            keyframe_due || changed,
        )
    }

    /// The bitrate to reconfigure the encoder to, when `target` is worth it.
    /// `keyframe_due`: the next frame is a keyframe anyway, so any real
    /// change is free.
    fn retarget(&mut self, target: u64, now: Instant, keyframe_due: bool) -> Option<u64> {
        if target == 0 || self.configured == 0 {
            return None;
        }
        let ratio = target as f64 / self.configured as f64;
        let severe = if ratio <= 0.55 {
            now.duration_since(*self.severe_since.get_or_insert(now)) >= SEVERE_CONGESTED_FOR
        } else {
            self.severe_since = None;
            false
        };
        let change = if keyframe_due {
            (ratio - 1.0).abs() > 0.05
        } else {
            let side = if ratio <= 0.85 {
                Side::Below
            } else if ratio >= 1.20 {
                Side::Above
            } else {
                Side::Near
            };
            if side != self.side {
                self.side = side;
                self.since = now;
            }
            let elapsed = now.duration_since(self.since);
            match side {
                Side::Below => severe || elapsed >= CONGESTED_FOR,
                Side::Above => elapsed >= RECOVERED_FOR,
                Side::Near => false,
            }
        };
        change.then(|| {
            self.severe_since = None;
            self.configured = target;
            self.side = Side::Near;
            target
        })
    }
}

/// Room left for the audio tracks and packet headers when reserving BWE.
const AUDIO_HEADROOM: u64 = 1_000_000;
/// The stream audio, the mic and packet headers, kept out of the estimate
/// before video takes the rest.
const AUDIO_RESERVE: u64 = 300_000;
/// Below this a screen is unreadable, so video stops yielding to congestion.
const MIN_VIDEO_BITRATE: u64 = 250_000;
/// Video gets what the settings allow, lowered to 90% of the uplink headroom
/// beside the audio so we stay below congestion instead of oscillating against
/// the link ceiling and stalling frames behind queued packets.
fn video_bitrate(ceiling: u64, estimate: Option<u64>) -> u64 {
    match estimate {
        Some(bps) => {
            let headroom = bps.saturating_sub(AUDIO_RESERVE).saturating_mul(9) / 10;
            ceiling.min(headroom.max(MIN_VIDEO_BITRATE))
        }
        None => ceiling,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn estimate_and_ceiling_share_one_budget() {
        let start = Instant::now();
        let mut rate = RateController::new(8 * MBPS, start);
        assert_eq!(
            rate.update(8 * MBPS, Some(4 * MBPS + AUDIO_RESERVE), start, true),
            Some(3_600_000)
        );
        assert_eq!(rate.update(2 * MBPS, None, start, false), Some(2 * MBPS));
        assert_eq!(rate.configured(), 2 * MBPS);
        assert_eq!(
            rate.update(2 * MBPS, Some(1), start, true),
            Some(MIN_VIDEO_BITRATE)
        );
        assert_eq!(rate.update(100_000, Some(1), start, false), Some(100_000));
        assert_eq!(RateController::probe_target(MBPS), 2 * MBPS);
    }

    const MBPS: u64 = 1_000_000;

    #[test]
    fn one_severe_sample_does_not_inherit_the_moderate_timer() {
        let start = Instant::now();
        let mut policy = RateController::new(10 * MBPS, start);
        assert_eq!(policy.retarget(8 * MBPS, start, false), None);
        let dip = start + Duration::from_millis(300);
        assert_eq!(policy.retarget(4 * MBPS, dip, false), None);
        assert_eq!(
            policy.retarget(4 * MBPS, dip + SEVERE_CONGESTED_FOR, false),
            Some(4 * MBPS)
        );
    }

    #[test]
    fn small_swings_ignored_unless_keyframe_due() {
        let start = Instant::now();
        let mut policy = RateController::new(8 * MBPS, start);
        for second in 0..30 {
            let target = if second % 2 == 0 { 7 * MBPS } else { 9 * MBPS };
            assert_eq!(
                policy.retarget(target, start + Duration::from_secs(second), false),
                None
            );
        }
        assert_eq!(policy.retarget(8_200_000, start, true), None);
        assert_eq!(policy.retarget(9 * MBPS, start, true), Some(9 * MBPS));
    }

    #[test]
    fn congestion_backs_off_promptly_and_recovery_waits_longer() {
        let start = Instant::now();
        let mut policy = RateController::new(10 * MBPS, start);

        // Transient dip resets the wait when target recovers.
        assert_eq!(policy.retarget(7 * MBPS, start, false), None);
        let t1 = start + Duration::from_millis(300);
        assert_eq!(policy.retarget(10 * MBPS, t1, false), None);

        // Sustained moderate congestion backs off after CONGESTED_FOR.
        let t2 = t1 + Duration::from_millis(100);
        assert_eq!(policy.retarget(7 * MBPS, t2, false), None);
        assert_eq!(
            policy.retarget(7 * MBPS, t2 + Duration::from_millis(500), false),
            None
        );
        let t3 = t2 + CONGESTED_FOR;
        assert_eq!(policy.retarget(7 * MBPS, t3, false), Some(7 * MBPS));

        // Severe congestion drops even faster (SEVERE_CONGESTED_FOR).
        assert_eq!(policy.retarget(3 * MBPS, t3, false), None);
        let t4 = t3 + SEVERE_CONGESTED_FOR;
        assert_eq!(policy.retarget(3 * MBPS, t4, false), Some(3 * MBPS));

        // Recovery waits RECOVERED_FOR before climbing back up.
        assert_eq!(policy.retarget(10 * MBPS, t4, false), None);
        assert_eq!(policy.retarget(10 * MBPS, t4 + CONGESTED_FOR, false), None);
        assert_eq!(
            policy.retarget(10 * MBPS, t4 + RECOVERED_FOR, false),
            Some(10 * MBPS)
        );
    }
}
