use std::time::Instant;

use gpui_kit::Global;

use lemon_theme::motion::{Ramp, STANDARD};

#[derive(Clone, Copy, Default)]
pub struct PageCovered(pub bool);

impl Global for PageCovered {}

pub struct PageCover {
    ramp: Ramp,
    covering: bool,
}

impl PageCover {
    pub fn cover(now: Instant) -> Self {
        Self {
            ramp: Ramp::new(1., 0., STANDARD, now),
            covering: true,
        }
    }

    pub fn uncover(&mut self, now: Instant, reduce_motion: bool) {
        let from = self.app_shown(now, reduce_motion);
        self.ramp = Ramp::new(from, 1., STANDARD, now);
        self.covering = false;
    }

    pub fn app_shown(&self, now: Instant, reduce_motion: bool) -> f32 {
        if reduce_motion {
            return if self.covering { 0. } else { 1. };
        }
        self.ramp.at(now)
    }

    pub fn lifted(&self, now: Instant, reduce_motion: bool) -> bool {
        !self.covering && self.app_shown(now, reduce_motion) >= 1.
    }

    pub fn moving(&self, now: Instant, reduce_motion: bool) -> bool {
        let shown = self.app_shown(now, reduce_motion);
        if self.covering {
            shown > 0.
        } else {
            shown < 1.
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn covering_hides_the_app_over_the_fade() {
        let start = Instant::now();
        let cover = PageCover::cover(start);
        assert_eq!(cover.app_shown(start, false), 1.);
        let mid = cover.app_shown(start + STANDARD / 2, false);
        assert!(mid > 0. && mid < 1.);
        assert_eq!(cover.app_shown(start + STANDARD, false), 0.);
        assert!(!cover.moving(start + STANDARD, false));
    }

    #[test]
    fn uncovering_midway_turns_back_from_where_it_was() {
        let start = Instant::now();
        let mut cover = PageCover::cover(start);
        let turn = start + STANDARD / 2;
        let there = cover.app_shown(turn, false);
        cover.uncover(turn, false);
        assert_eq!(cover.app_shown(turn, false), there);
        assert!(!cover.lifted(turn, false));
        assert!(cover.lifted(turn + STANDARD, false));
    }

    #[test]
    fn reduced_motion_jumps_to_the_end() {
        let start = Instant::now();
        let mut cover = PageCover::cover(start);
        assert_eq!(cover.app_shown(start, true), 0.);
        cover.uncover(start, true);
        assert!(cover.lifted(start, true));
    }
}
