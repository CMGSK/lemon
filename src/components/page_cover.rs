//! Fades the app out behind a page that takes the whole window, such as
//! settings, and back in when the page closes. The page then sits on the
//! window's own frost: gpui can't blur what it draws, so glass under a page
//! only works with the app out of the way.

use std::time::{Duration, Instant};

use gpui_kit::Global;

const FADE: Duration = Duration::from_millis(180);

/// Whether a page hides the app outright, for things drawn outside GPUI,
/// such as a stream's native surface, that would show through its glass.
#[derive(Clone, Copy, Default)]
pub(crate) struct PageCovered(pub bool);

impl Global for PageCovered {}

pub(super) struct PageCover {
    since: Instant,
    /// How much of the app showed when the fade began.
    from: f32,
    covering: bool,
}

impl PageCover {
    pub(super) fn cover(now: Instant) -> Self {
        Self {
            since: now,
            from: 1.,
            covering: true,
        }
    }

    /// Turns a cover back the other way from wherever it has got to.
    pub(super) fn uncover(&mut self, now: Instant, reduce_motion: bool) {
        self.from = self.app_shown(now, reduce_motion);
        self.since = now;
        self.covering = false;
    }

    /// How much of the app shows, from 0 (hidden) to 1 (all of it).
    pub(super) fn app_shown(&self, now: Instant, reduce_motion: bool) -> f32 {
        let target = if self.covering { 0. } else { 1. };
        if reduce_motion {
            return target;
        }
        let t = (now.saturating_duration_since(self.since).as_secs_f32() / FADE.as_secs_f32())
            .clamp(0., 1.);
        let eased = 1. - (1. - t).powi(3);
        self.from + (target - self.from) * eased
    }

    /// Whether the fade is over and the app is back in full.
    pub(super) fn lifted(&self, now: Instant, reduce_motion: bool) -> bool {
        !self.covering && self.app_shown(now, reduce_motion) >= 1.
    }

    /// Whether the fade still has frames to draw.
    pub(super) fn moving(&self, now: Instant, reduce_motion: bool) -> bool {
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
        let mid = cover.app_shown(start + FADE / 2, false);
        assert!(mid > 0. && mid < 1.);
        assert_eq!(cover.app_shown(start + FADE, false), 0.);
        assert!(!cover.moving(start + FADE, false));
    }

    #[test]
    fn uncovering_midway_turns_back_from_where_it_was() {
        let start = Instant::now();
        let mut cover = PageCover::cover(start);
        let turn = start + FADE / 2;
        let there = cover.app_shown(turn, false);
        cover.uncover(turn, false);
        assert_eq!(cover.app_shown(turn, false), there);
        assert!(!cover.lifted(turn, false));
        assert!(cover.lifted(turn + FADE, false));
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
