//! The display's frame interval, learned from when frames actually run, so a
//! glide steps by whole frames instead of by callback-timing noise.

use std::time::Instant;

/// Until a frame has been seen, assume a 60 Hz display.
const DEFAULT_INTERVAL: f32 = 1. / 60.;
/// Intervals outside this are pauses or bursts, not the display's rhythm.
const SHORTEST: f32 = 1. / 400.;
const LONGEST: f32 = 1. / 20.;
/// How far each new frame pulls the estimate: slow enough to ignore jitter,
/// quick enough to follow a move to another monitor.
const LEARN_RATE: f32 = 0.1;

pub(super) struct Cadence {
    interval: f32,
    learned: bool,
}

impl Cadence {
    pub(super) fn new() -> Self {
        Self {
            interval: DEFAULT_INTERVAL,
            learned: false,
        }
    }

    /// How much animation time this frame shows: whole display frames since
    /// `previous`, or one frame for a glide's first.
    pub(super) fn step(&mut self, previous: Option<Instant>, now: Instant) -> f32 {
        let Some(previous) = previous else {
            return self.interval;
        };
        let raw = now.saturating_duration_since(previous).as_secs_f32();
        self.learn(raw);
        let frames = (raw / self.interval)
            .round()
            .clamp(1., (LONGEST / self.interval).max(1.));
        frames * self.interval
    }

    fn learn(&mut self, raw: f32) {
        if !(SHORTEST..=LONGEST).contains(&raw) {
            return;
        }
        if !self.learned {
            self.interval = raw;
            self.learned = true;
        } else if raw < self.interval * 1.5 {
            // A dropped frame is two intervals, not a slower display.
            self.interval += (raw - self.interval) * LEARN_RATE;
        }
    }
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use super::*;

    fn feed(cadence: &mut Cadence, intervals_ms: &[f32]) -> Vec<f32> {
        let mut now = Instant::now();
        let mut previous = Some(now);
        intervals_ms
            .iter()
            .map(|&ms| {
                now += Duration::from_secs_f32(ms / 1000.);
                let step = cadence.step(previous, now);
                previous = Some(now);
                step
            })
            .collect()
    }

    #[test]
    fn jittery_callbacks_step_by_even_frames() {
        let mut cadence = Cadence::new();
        let jitter = [6.9, 7.0, 6.9, 8.6, 5.3, 7.4, 6.5, 8.1, 5.8, 7.0, 6.9, 7.1];
        let steps = feed(&mut cadence, &[6.94; 30]);
        assert!((steps.last().unwrap() - 0.00694).abs() < 1e-4);
        let steps = feed(&mut cadence, &jitter);
        let (min, max) = steps
            .iter()
            .fold((f32::MAX, 0f32), |(lo, hi), &s| (lo.min(s), hi.max(s)));
        assert!(
            max - min < 0.0005,
            "steps should stay even, got {min}..{max}"
        );
    }

    #[test]
    fn a_dropped_frame_counts_as_two() {
        let mut cadence = Cadence::new();
        feed(&mut cadence, &[16.67; 10]);
        let steps = feed(&mut cadence, &[33.3]);
        assert!((steps[0] - 0.0333).abs() < 5e-4);
        let steps = feed(&mut cadence, &[16.67]);
        assert!(
            (steps[0] - 0.01667).abs() < 5e-4,
            "estimate shouldn't drift"
        );
    }

    #[test]
    fn a_glides_first_frame_is_one_interval() {
        let mut cadence = Cadence::new();
        feed(&mut cadence, &[8.33; 10]);
        assert!((cadence.step(None, Instant::now()) - 0.00833).abs() < 2e-4);
    }
}
