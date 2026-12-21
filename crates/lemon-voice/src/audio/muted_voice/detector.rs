const MIN_RMS: f32 = 0.0015;
const OVER_FLOOR: f32 = 2.;
const FLOOR_FALL: f32 = 0.5;
const FLOOR_RISE: f32 = 0.002;
const ONSET: u8 = 8;
const MOST: u8 = 25;
const ATTACK: f32 = 0.4;
const RELEASE: f32 = 0.12;
const QUIETEST: f32 = 0.6;
const FULL_RANGE_DB: f32 = 24.;
const SILENT: f32 = 0.02;

#[derive(Default)]
pub struct MutedVoiceDetector {
    floor: Option<f32>,
    voiced: u8,
    active: bool,
    level: f32,
}

impl MutedVoiceDetector {
    pub fn frame(&mut self, rms: f32) -> f32 {
        let floor = self.floor.get_or_insert(rms);
        let threshold = (*floor * OVER_FLOOR).max(MIN_RMS);
        let step = if rms < *floor { FLOOR_FALL } else { FLOOR_RISE };
        *floor += (rms - *floor) * step;

        let voiced = rms > threshold;
        self.voiced = if voiced {
            (self.voiced + 1).min(MOST)
        } else {
            self.voiced.saturating_sub(1)
        };
        self.active = if self.active {
            self.voiced > 0
        } else {
            self.voiced >= ONSET
        };

        let target = if self.active && voiced {
            let over_db = 20. * (rms / threshold).log10();
            (QUIETEST + (1. - QUIETEST) * over_db / FULL_RANGE_DB).clamp(QUIETEST, 1.)
        } else {
            0.
        };
        let rate = if target > self.level { ATTACK } else { RELEASE };
        self.level += (target - self.level) * rate;
        if target == 0. && self.level < SILENT {
            self.level = 0.;
        }
        self.level
    }
}

#[cfg(test)]
mod tests {
    use super::MutedVoiceDetector;

    const ROOM: f32 = 0.0005;
    const VOICE: f32 = 0.05;
    const CLICK: f32 = 0.3;

    fn run(detector: &mut MutedVoiceDetector, frames: impl IntoIterator<Item = f32>) -> Vec<f32> {
        frames.into_iter().map(|rms| detector.frame(rms)).collect()
    }

    fn settled() -> MutedVoiceDetector {
        let mut detector = MutedVoiceDetector::default();
        run(&mut detector, [ROOM; 50]);
        detector
    }

    #[test]
    fn sustained_voice_raises_the_level_after_about_150_ms() {
        let mut detector = settled();
        let levels = run(&mut detector, [VOICE; 15]);
        assert!(levels[..6].iter().all(|&l| l == 0.), "{levels:?}");
        assert!(levels[14] > 0.4, "{levels:?}");
    }

    #[test]
    fn a_single_click_never_shows() {
        let mut detector = settled();
        let mut frames = vec![CLICK];
        frames.extend([ROOM; 50]);
        assert!(run(&mut detector, frames).iter().all(|&l| l == 0.));
    }

    #[test]
    fn typing_never_shows() {
        let mut detector = settled();
        let key = [CLICK, CLICK * 0.5, ROOM, ROOM, ROOM];
        let levels = run(&mut detector, key.iter().copied().cycle().take(5 * 40));
        assert!(levels.iter().all(|&l| l == 0.), "{levels:?}");
    }

    #[test]
    fn the_level_fades_out_smoothly_once_you_stop() {
        let mut detector = settled();
        run(&mut detector, [VOICE; 30]);
        let fading = run(&mut detector, [ROOM; 75]);
        assert!(fading.windows(2).all(|w| w[1] <= w[0]), "{fading:?}");
        assert!(fading[0] > 0.2, "no sudden drop: {fading:?}");
        assert_eq!(fading.last(), Some(&0.), "{fading:?}");
    }

    #[test]
    fn a_steady_noisy_room_is_not_voice() {
        let mut detector = MutedVoiceDetector::default();
        assert!(run(&mut detector, [0.02; 200]).iter().all(|&l| l == 0.));
    }

    #[test]
    fn louder_voice_shows_stronger() {
        let mut quiet = settled();
        let mut loud = settled();
        let quiet = run(&mut quiet, [0.003; 30]);
        let loud = run(&mut loud, [0.2; 30]);
        assert!(loud[29] > quiet[29] + 0.2, "{quiet:?} {loud:?}");
    }

    #[test]
    fn quiet_talking_into_a_quiet_mic_shows_clearly() {
        let mut detector = MutedVoiceDetector::default();
        run(&mut detector, [0.0004; 50]);
        let levels = run(&mut detector, [0.004; 15]);
        assert!(levels[14] > 0.5, "{levels:?}");
    }

    #[test]
    fn gaps_between_syllables_do_not_stop_it() {
        let mut detector = settled();
        let syllables = [VOICE * 0.3, VOICE * 0.3, VOICE * 0.3, ROOM];
        let levels = run(&mut detector, syllables.iter().copied().cycle().take(20));
        assert!(levels[19] > 0.4, "{levels:?}");
    }
}
