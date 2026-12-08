//! Make-up gain after denoising: brings speech to a steady level over a few
//! seconds, so a quiet mic is heard, while leaving the rise and fall within
//! words alone and not boosting the silence between them.

/// The speech level it aims for, as RMS of samples in [-1, 1].
const TARGET_DB: f32 = -20.0;
const MIN_GAIN: f32 = 0.25;
const MAX_GAIN: f32 = 8.0;
/// Below this RMS a block isn't speech and leaves the level as it is.
const SPEECH: f32 = 0.003;
/// How long the level takes to follow speech getting louder, and quieter,
/// in seconds. Long enough not to squash single syllables.
const RISE: f32 = 0.5;
const FALL: f32 = 3.0;
/// Headroom left under full scale, so loud bursts don't clip.
const PEAK: f32 = 0.98;

pub struct MakeUpGain {
    /// The speech level, in dB, followed slowly.
    level: f32,
    /// The gain the last block ended on.
    gain: f32,
    rise: f32,
    fall: f32,
}

impl MakeUpGain {
    /// For blocks of `block` samples at `sample_rate`.
    pub fn new(block: usize, sample_rate: u32) -> Self {
        let seconds = block as f32 / sample_rate as f32;
        let step = |time: f32| 1.0 - (-seconds / time).exp();
        Self {
            level: TARGET_DB,
            gain: 1.0,
            rise: step(RISE),
            fall: step(FALL),
        }
    }

    /// Scales one block of samples in [-1, 1], ramping from the last block's
    /// gain to this one's so the change doesn't click.
    pub fn apply(&mut self, samples: &mut [f32]) {
        let rms = (samples.iter().map(|s| s * s).sum::<f32>() / samples.len() as f32).sqrt();
        let peak = samples.iter().fold(0f32, |peak, s| peak.max(s.abs()));
        if rms > SPEECH {
            let db = 20.0 * rms.log10();
            let step = if db > self.level {
                self.rise
            } else {
                self.fall
            };
            self.level += (db - self.level) * step;
        }
        let mut gain = 10f32
            .powf((TARGET_DB - self.level) / 20.0)
            .clamp(MIN_GAIN, MAX_GAIN);
        // Clipping is worse than a click, so a burst drops the gain at once.
        let mut from = self.gain;
        if peak * gain > PEAK {
            gain = PEAK / peak;
            from = from.min(gain);
        }
        let last = samples.len() as f32;
        for (i, sample) in samples.iter_mut().enumerate() {
            *sample *= from + (gain - from) * (i + 1) as f32 / last;
        }
        self.gain = gain;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tone(level: f32) -> Vec<f32> {
        (0..480)
            .map(|i| level * (i as f32 * 0.05).sin() * std::f32::consts::SQRT_2)
            .collect()
    }

    fn rms(samples: &[f32]) -> f32 {
        (samples.iter().map(|s| s * s).sum::<f32>() / samples.len() as f32).sqrt()
    }

    /// A gain that has listened to ten seconds of speech at `level`.
    fn settled(level: f32) -> MakeUpGain {
        let mut gain = MakeUpGain::new(480, 48_000);
        for _ in 0..1000 {
            gain.apply(&mut tone(level));
        }
        gain
    }

    #[test]
    fn quiet_speech_is_brought_up_to_the_target() {
        let mut block = tone(0.03);
        settled(0.03).apply(&mut block);
        let db = 20.0 * rms(&block).log10();
        assert!((db - TARGET_DB).abs() < 1.0, "{db} dB");
    }

    #[test]
    fn a_louder_syllable_stays_louder() {
        let mut gain = settled(0.03);
        let mut quiet = tone(0.03);
        gain.apply(&mut quiet);
        let mut loud = tone(0.06);
        gain.apply(&mut loud);
        assert!(rms(&loud) / rms(&quiet) > 1.8);
    }

    #[test]
    fn silence_is_not_boosted() {
        let mut gain = settled(1e-4);
        let mut block = tone(1e-4);
        gain.apply(&mut block);
        assert!((rms(&block) - 1e-4).abs() < 1e-6);
    }

    #[test]
    fn loud_bursts_do_not_clip() {
        let mut gain = settled(0.01);
        let mut block = tone(0.6);
        gain.apply(&mut block);
        assert!(block.iter().all(|s| s.abs() <= PEAK + 1e-4));
    }
}
