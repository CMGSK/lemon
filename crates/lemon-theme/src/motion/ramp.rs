use std::time::{Duration, Instant};

use gpui_kit::{App, Window};

use super::ease_out;

#[derive(Clone, Copy)]
pub struct Ramp {
    from: f32,
    to: f32,
    since: Instant,
    duration: Duration,
    curve: fn(f32) -> f32,
}

impl Ramp {
    pub fn new(from: f32, to: f32, duration: Duration, now: Instant) -> Self {
        Self {
            from,
            to,
            since: now,
            duration,
            curve: ease_out,
        }
    }

    pub fn eased(self, curve: fn(f32) -> f32) -> Self {
        Self { curve, ..self }
    }

    pub fn turn(&mut self, to: f32, duration: Duration, now: Instant) {
        *self = Self::new(self.at(now), to, duration, now);
    }

    pub fn at(&self, now: Instant) -> f32 {
        let elapsed = now.saturating_duration_since(self.since);
        if elapsed >= self.duration {
            return self.to;
        }
        let t = elapsed.as_secs_f32() / self.duration.as_secs_f32();
        self.from + (self.to - self.from) * (self.curve)(t)
    }

    pub fn sample(&self, window: &Window, cx: &App) -> f32 {
        if cx.reduce_motion() {
            return self.to;
        }
        let now = cx.background_executor().now();
        if self.moving(now) {
            window.request_animation_frame();
        }
        self.at(now)
    }

    pub fn moving(&self, now: Instant) -> bool {
        self.from != self.to && now.saturating_duration_since(self.since) < self.duration
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const LENGTH: Duration = Duration::from_millis(100);

    #[test]
    fn it_runs_from_one_end_to_the_other_and_stops() {
        let start = Instant::now();
        let ramp = Ramp::new(0., 1., LENGTH, start);
        assert_eq!(ramp.at(start), 0.);
        assert!(ramp.at(start + LENGTH / 2) > 0.5);
        assert!(ramp.moving(start + LENGTH / 2));
        assert_eq!(ramp.at(start + LENGTH), 1.);
        assert!(!ramp.moving(start + LENGTH));
    }

    #[test]
    fn turning_midway_goes_on_from_where_it_was() {
        let start = Instant::now();
        let mut ramp = Ramp::new(0., 1., LENGTH, start);
        let middle = start + LENGTH / 2;
        let there = ramp.at(middle);
        ramp.turn(0., LENGTH, middle);
        assert_eq!(ramp.at(middle), there);
        assert_eq!(ramp.at(middle + LENGTH), 0.);
    }
}
