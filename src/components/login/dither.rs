//! Ordered dithering: an 8×8 Bayer matrix turns a smooth level into a
//! pattern of a few flat tones, the way old printers faked grey.

const SIDE: usize = 8;

/// The 8×8 Bayer matrix, each cell's rank out of 64.
const BAYER: [[u8; SIDE]; SIDE] = [
    [0, 32, 8, 40, 2, 34, 10, 42],
    [48, 16, 56, 24, 50, 18, 58, 26],
    [12, 44, 4, 36, 14, 46, 6, 38],
    [60, 28, 52, 20, 62, 30, 54, 22],
    [3, 35, 11, 43, 1, 33, 9, 41],
    [51, 19, 59, 27, 49, 17, 57, 25],
    [15, 47, 7, 39, 13, 45, 5, 37],
    [63, 31, 55, 23, 61, 29, 53, 21],
];

/// The cutoff in (0, 1) a level must pass to light the cell at `x, y`.
pub(super) fn threshold(x: usize, y: usize) -> f32 {
    (f32::from(BAYER[y % SIDE][x % SIDE]) + 0.5) / 64.
}

/// Which of `tones` flat tones the cell at `x, y` takes for `level` in
/// 0..=1: a level between two tones lights the upper one in a share of
/// cells that matches how far along it is.
pub(super) fn tone(level: f32, x: usize, y: usize, tones: usize) -> usize {
    let top = tones.saturating_sub(1);
    let scaled = level.clamp(0., 1.) * top as f32;
    let lower = scaled.floor();
    let tone = lower as usize + usize::from(scaled - lower > threshold(x, y));
    tone.min(top)
}

/// A steady pseudo-random value in 0..1 for the cell at `x, y`.
#[inline]
pub(super) fn grain(x: usize, y: usize) -> f32 {
    let mut h = (x as u32).wrapping_mul(0x9e37_79b1) ^ (y as u32).wrapping_mul(0x85eb_ca77);
    h ^= h >> 15;
    h = h.wrapping_mul(0x2c1b_3c6d);
    h ^= h >> 12;
    (h & 0x00ff_ffff) as f32 * (1.0 / 16_777_216.0)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn lit_share(level: f32) -> f32 {
        let lit = (0..SIDE)
            .flat_map(|y| (0..SIDE).map(move |x| (x, y)))
            .filter(|&(x, y)| tone(level, x, y, 2) == 1)
            .count();
        lit as f32 / 64.
    }

    #[test]
    fn the_lit_share_of_a_tile_tracks_the_level() {
        assert_eq!(lit_share(0.), 0.);
        assert_eq!(lit_share(1.), 1.);
        assert!((lit_share(0.25) - 0.25).abs() < 0.02);
        assert!((lit_share(0.5) - 0.5).abs() < 0.02);
    }

    #[test]
    fn levels_between_two_tones_only_mix_those_two() {
        for y in 0..SIDE {
            for x in 0..SIDE {
                assert!(matches!(tone(0.3, x, y, 5), 1 | 2));
            }
        }
        assert_eq!(tone(2., 0, 0, 5), 4);
        assert_eq!(tone(-1., 3, 3, 5), 0);
    }
}
