use std::time::Duration;

const RISE: f32 = 0.6;
const HOLD: f32 = 0.18;
const DRAIN: f32 = 0.75;
const SLOSH: f32 = 22.;

pub(super) const FLIP: Duration = Duration::from_millis(((RISE + HOLD / 2.) * 1000.) as u64);
pub(super) const DONE: Duration = Duration::from_millis(((RISE + HOLD + DRAIN) * 1000.) as u64);

pub(super) fn level(t: f32, height: f32) -> f32 {
    let below = height + SLOSH * 2.;
    let above = -SLOSH * 2.;
    if t < RISE {
        let p = t / RISE;
        let eased = if p < 0.5 {
            4. * p * p * p
        } else {
            1. - (-2. * p + 2.).powi(3) / 2.
        };
        below + (above - below) * eased
    } else if t < RISE + HOLD {
        above
    } else {
        let p = ((t - RISE - HOLD) / DRAIN).min(1.);
        above + (below - above) * p * p
    }
}

pub(super) fn surface(t: f32, x: f32, height: f32, phase: f32) -> f32 {
    level(t, height)
        + SLOSH * 0.6 * (x * 0.021 + t * 7. + phase).sin()
        + SLOSH * 0.4 * (x * 0.047 - t * 11. + phase * 2.3).sin()
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct Bubble {
    pub x: f32,
    pub y: f32,
    pub r: f32,
}

pub(super) fn bubbles(t: f32, width: f32, height: f32, count: usize) -> Vec<Bubble> {
    (0..count)
        .filter_map(|i| {
            let seed = |salt: f32| {
                ((i as f32 * 12.9898 + salt).sin() * 43_758.547)
                    .fract()
                    .abs()
            };
            let r = 2. + seed(1.) * 5.;
            let x = seed(2.) * width;
            let speed = 140. + seed(3.) * 260.;
            let travel = height + r * 4.;
            let y = height + r * 2. - (seed(4.) * travel + t * speed) % travel;
            (y - r > surface(t, x, height, 0.)).then_some(Bubble { x, y, r })
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    const HEIGHT: f32 = 800.;
    const WIDTH: f32 = 1200.;

    fn seconds(at: Duration) -> f32 {
        at.as_secs_f32()
    }

    fn highest_wave(t: f32) -> f32 {
        (0..=WIDTH as usize)
            .map(|x| surface(t, x as f32, HEIGHT, 0.))
            .fold(f32::INFINITY, f32::min)
    }

    fn lowest_wave(t: f32) -> f32 {
        (0..=WIDTH as usize)
            .map(|x| surface(t, x as f32, HEIGHT, 0.))
            .fold(f32::NEG_INFINITY, f32::max)
    }

    #[test]
    fn it_starts_and_ends_out_of_sight() {
        assert!(highest_wave(0.) > HEIGHT);
        assert!(highest_wave(seconds(DONE)) > HEIGHT);
    }

    #[test]
    fn everything_is_covered_when_the_theme_flips() {
        let flip = seconds(FLIP);
        for t in [flip - 0.05, flip, flip + 0.05] {
            assert!(lowest_wave(t) < 0., "a gap at {t}s");
        }
    }

    #[test]
    fn it_rises_then_falls() {
        let flip = seconds(FLIP);
        assert!(level(0.2, HEIGHT) > level(0.4, HEIGHT));
        assert!(level(flip + 0.3, HEIGHT) < level(flip + 0.5, HEIGHT));
    }

    #[test]
    fn bubbles_stay_inside_the_juice() {
        for t in [0.3, 0.5, 0.7, 1.0, 1.2] {
            for bubble in bubbles(t, WIDTH, HEIGHT, 60) {
                assert!(bubble.y - bubble.r > surface(t, bubble.x, HEIGHT, 0.));
            }
        }
        assert!(!bubbles(seconds(FLIP), WIDTH, HEIGHT, 60).is_empty());
    }
}
