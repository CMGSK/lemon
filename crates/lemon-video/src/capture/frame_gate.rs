use std::time::{Duration, Instant};

#[derive(Debug, Default)]
pub struct FrameGate {
    next_due: Option<Instant>,
}

impl FrameGate {
    #[inline]
    fn period(fps: u32) -> Duration {
        Duration::from_secs_f64(1.0 / f64::from(fps.max(1)))
    }

    #[inline]
    fn margin(period: Duration) -> Duration {
        (period / 10).min(Duration::from_millis(2))
    }

    #[inline]
    pub fn is_due(&self, now: Instant, fps: u32) -> bool {
        let Some(due) = self.next_due else {
            return true;
        };
        let margin = Self::margin(Self::period(fps));
        now >= due.checked_sub(margin).unwrap_or(due)
    }

    #[inline]
    pub fn record(&mut self, now: Instant, fps: u32) {
        let period = Self::period(fps);
        let margin = Self::margin(period);
        self.next_due = Some(match self.next_due {
            None => now + period,
            Some(due) => {
                let advanced = due + period;
                if advanced < now + margin {
                    now + period
                } else {
                    advanced
                }
            }
        });
    }

    #[cfg(test)]
    pub fn allow(&mut self, now: Instant, fps: u32) -> bool {
        if !self.is_due(now, fps) {
            return false;
        }
        self.record(now, fps);
        true
    }

    // Half a frame early, so the desktop has the request before it draws that refresh.
    pub fn wait_to_ask(&self, now: Instant, fps: u32) -> Duration {
        let lead = Self::period(fps) / 2;
        self.next_due.map_or(Duration::ZERO, |due| {
            due.saturating_duration_since(now + lead)
        })
    }

    pub fn reset(&mut self) {
        self.next_due = None;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn simulate(compositor_hz: u32, target_fps: u32, seconds: u32) -> u32 {
        let mut gate = FrameGate::default();
        let start = Instant::now();
        let ticks = compositor_hz * seconds;
        let mut accepted = 0u32;
        for i in 0..ticks {
            let now = start + Duration::from_secs_f64(f64::from(i) / f64::from(compositor_hz));
            if gate.allow(now, target_fps) {
                accepted += 1;
            }
        }
        accepted
    }

    #[test]
    fn frame_gate_hits_exact_cadence_on_high_hz_displays() {
        assert_eq!(simulate(240, 30, 1), 30);
        assert_eq!(simulate(240, 15, 1), 15);
        assert_eq!(simulate(240, 60, 1), 60);
        assert_eq!(simulate(144, 60, 1), 60);
        assert_eq!(simulate(144, 30, 1), 30);
        assert_eq!(simulate(144, 15, 1), 15);
        assert_eq!(simulate(60, 60, 1), 60);
        assert_eq!(simulate(60, 30, 1), 30);
    }

    #[test]
    fn asking_ahead_keeps_up_with_a_desktop_that_answers_late() {
        for (refresh, fps) in [(60, 60), (60, 30), (144, 60), (360, 60)] {
            let refresh = Duration::from_secs(1) / refresh;
            let start = Instant::now();
            let mut gate = FrameGate::default();
            let (mut now, mut frames) = (start, 0);
            while now < start + Duration::from_secs(1) {
                let asked = now + gate.wait_to_ask(now, fps) - start;
                let drawn = refresh * (asked.div_duration_f64(refresh) as u32 + 1);
                now = start + drawn + Duration::from_millis(4);
                gate.record(now, fps);
                frames += 1;
            }
            assert!(frames >= fps - 1 && frames <= fps + 1, "{frames} of {fps}");
        }
    }

    #[test]
    fn frame_gate_absorbs_matching_refresh_jitter() {
        let mut gate = FrameGate::default();
        let start = Instant::now();
        let mut accepted = 0u32;
        for i in 0..60u32 {
            let nominal_ms = f64::from(i) * (1000.0 / 60.0);
            let jitter_ms = if i == 0 {
                0.0
            } else if i % 2 == 1 {
                -1.2
            } else {
                1.2
            };
            let now = start + Duration::from_secs_f64((nominal_ms + jitter_ms) / 1000.0);
            if gate.allow(now, 60) {
                accepted += 1;
            }
        }
        assert_eq!(accepted, 60);
    }

    #[test]
    fn frame_gate_does_not_burst_after_idle_pause() {
        let mut gate = FrameGate::default();
        let t0 = Instant::now();
        assert!(gate.allow(t0, 30));
        let t_resume = t0 + Duration::from_secs(5);
        assert!(gate.allow(t_resume, 30));
        assert!(!gate.allow(t_resume + Duration::from_millis(4), 30));
        assert!(!gate.allow(t_resume + Duration::from_millis(20), 30));
        assert!(gate.allow(t_resume + Duration::from_millis(33), 30));
    }
}
