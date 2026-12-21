#[cfg(test)]
const TARGET_DB: f32 = -15.0;
const TARGET_POWER: f32 = 0.031_622_776;
const MIN_GAIN: f32 = 0.25;
const MAX_GAIN_DENOISED: f32 = 16.0;
const MAX_GAIN_RAW: f32 = 8.0;
const SPEECH_DENOISED: f32 = 0.001;
const SPEECH_RAW: f32 = 0.008;
const LEVEL_TIME: f32 = 1.5;
const GAIN_ATTACK: f32 = 0.25;
const GAIN_RELEASE: f32 = 0.6;
const PEAK: f32 = 0.98;

pub struct MakeUpGain {
    speech_power: f32,
    active_hops: u32,
    gain: f32,
    level_alpha: f32,
    attack_alpha: f32,
    release_alpha: f32,
}

impl MakeUpGain {
    pub fn new(block: usize, sample_rate: u32) -> Self {
        let seconds = block as f32 / sample_rate as f32;
        let step = |time: f32| 1.0 - (-seconds / time).exp();
        Self {
            speech_power: TARGET_POWER,
            active_hops: 0,
            gain: 1.0,
            level_alpha: step(LEVEL_TIME),
            attack_alpha: step(GAIN_ATTACK),
            release_alpha: step(GAIN_RELEASE),
        }
    }

    pub fn gain(&self) -> f32 {
        self.gain
    }

    pub fn reset(&mut self) {
        self.speech_power = TARGET_POWER;
        self.active_hops = 0;
        self.gain = 1.0;
    }

    pub fn apply(&mut self, samples: &mut [f32], denoised: bool) {
        if samples.is_empty() {
            return;
        }
        let mut sq = [0.0f32; 4];
        let mut pk = [0.0f32; 4];
        let (chunks, tail) = samples.as_chunks::<4>();
        for &[s0, s1, s2, s3] in chunks {
            sq[0] += s0 * s0;
            sq[1] += s1 * s1;
            sq[2] += s2 * s2;
            sq[3] += s3 * s3;
            pk[0] = pk[0].max(s0.abs());
            pk[1] = pk[1].max(s1.abs());
            pk[2] = pk[2].max(s2.abs());
            pk[3] = pk[3].max(s3.abs());
        }
        let mut sum_sq = (sq[0] + sq[1]) + (sq[2] + sq[3]);
        let mut peak = pk[0].max(pk[1]).max(pk[2]).max(pk[3]);
        for &s in tail {
            sum_sq += s * s;
            peak = peak.max(s.abs());
        }
        let mean_sq = sum_sq / samples.len() as f32;
        let speech_threshold = if denoised {
            SPEECH_DENOISED
        } else {
            SPEECH_RAW
        };
        let max_gain = if denoised {
            MAX_GAIN_DENOISED
        } else {
            MAX_GAIN_RAW
        };

        let mut gain = self.gain;
        if mean_sq > speech_threshold * speech_threshold {
            self.active_hops = self.active_hops.saturating_add(1);
            let alpha = (1.0 / self.active_hops as f32).max(self.level_alpha);
            self.speech_power += (mean_sq - self.speech_power) * alpha;
            let desired = (TARGET_POWER / self.speech_power)
                .sqrt()
                .clamp(MIN_GAIN, max_gain);
            let gain_alpha = if desired < gain {
                self.attack_alpha
            } else {
                self.release_alpha
            };
            gain += (desired - gain) * gain_alpha;
        } else if gain > max_gain {
            gain += (max_gain - gain) * self.attack_alpha;
        }

        let mut from = self.gain;
        if peak * gain > PEAK {
            gain = PEAK / peak;
            from = from.min(gain);
        }
        if (gain - from).abs() < 1e-6 {
            for sample in samples.iter_mut() {
                *sample *= gain;
            }
        } else {
            let step = (gain - from) / samples.len() as f32;
            let step4 = step * 4.0;
            let mut g = [
                from + step,
                from + step * 2.0,
                from + step * 3.0,
                from + step * 4.0,
            ];
            let (chunks, tail) = samples.as_chunks_mut::<4>();
            for chunk in chunks {
                chunk[0] *= g[0];
                chunk[1] *= g[1];
                chunk[2] *= g[2];
                chunk[3] *= g[3];
                g[0] += step4;
                g[1] += step4;
                g[2] += step4;
                g[3] += step4;
            }
            let mut cur = g[0] - step;
            for sample in tail {
                cur += step;
                *sample *= cur;
            }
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

    fn settled(level: f32) -> MakeUpGain {
        let mut gain = MakeUpGain::new(480, 48_000);
        for _ in 0..1000 {
            gain.apply(&mut tone(level), true);
        }
        gain
    }

    #[test]
    fn quiet_speech_is_brought_up_to_the_target() {
        let mut block = tone(0.03);
        settled(0.03).apply(&mut block, true);
        let db = 20.0 * rms(&block).log10();
        assert!((db - TARGET_DB).abs() < 1.0, "{db} dB");
    }

    #[test]
    fn quiet_speech_converges_within_two_seconds() {
        let mut gain = MakeUpGain::new(480, 48_000);
        let mut block = Vec::new();
        for _ in 0..200 {
            block = tone(0.02);
            gain.apply(&mut block, true);
        }
        let db = 20.0 * rms(&block).log10();
        assert!(
            (db - TARGET_DB).abs() < 1.5,
            "expected near {TARGET_DB} dB after 2 s, got {db} dB"
        );
    }

    #[test]
    fn fluctuating_speech_tracks_true_rms_without_peak_bias() {
        let mut gain = MakeUpGain::new(480, 48_000);
        let pattern = [
            0.20f32, 0.20, 0.08, 0.08, 0.08, 0.08, 0.08, 0.03, 0.03, 0.03,
        ];
        for _ in 0..100 {
            for &level in &pattern {
                gain.apply(&mut tone(level), true);
            }
        }
        let mut total_sq = 0.0f32;
        let mut count = 0usize;
        for &level in &pattern {
            let mut block = tone(level);
            gain.apply(&mut block, true);
            total_sq += block.iter().map(|s| s * s).sum::<f32>();
            count += block.len();
        }
        let avg_db = 20.0 * (total_sq / count as f32).sqrt().log10();
        assert!(
            (avg_db - TARGET_DB).abs() < 1.0,
            "expected average speech RMS near {TARGET_DB} dB, got {avg_db} dB"
        );
    }

    #[test]
    fn a_louder_syllable_stays_louder() {
        let mut gain = settled(0.03);
        let mut quiet = tone(0.03);
        gain.apply(&mut quiet, true);
        let mut loud = tone(0.06);
        gain.apply(&mut loud, true);
        assert!(rms(&loud) / rms(&quiet) > 1.8);
    }

    #[test]
    fn silence_is_not_boosted() {
        let mut gain = settled(1e-4);
        let mut block = tone(1e-4);
        gain.apply(&mut block, true);
        assert!((rms(&block) - 1e-4).abs() < 1e-6);
    }

    #[test]
    fn raw_mode_ignores_low_room_noise_and_levels_speech() {
        let mut gain = MakeUpGain::new(480, 48_000);
        let expected_noise = rms(&tone(0.004));
        for _ in 0..500 {
            let mut noise = tone(0.004);
            gain.apply(&mut noise, false);
            assert!((rms(&noise) - expected_noise).abs() < 1e-6);
        }
        let mut speech = Vec::new();
        for _ in 0..400 {
            speech = tone(0.03);
            gain.apply(&mut speech, false);
        }
        let db = 20.0 * rms(&speech).log10();
        assert!((db - TARGET_DB).abs() < 1.0, "{db} dB");
    }

    #[test]
    fn loud_bursts_do_not_clip() {
        let mut gain = settled(0.01);
        let mut block = tone(0.6);
        gain.apply(&mut block, true);
        assert!(block.iter().all(|s| s.abs() <= PEAK + 1e-4));
    }

    #[test]
    fn reset_clears_previous_microphone_gain() {
        let mut gain = settled(0.02);
        gain.reset();
        let mut block = tone(0.1);
        gain.apply(&mut block, true);
        assert!(
            rms(&block) < 0.2,
            "unexpected leftover boost: {}",
            rms(&block)
        );
    }
}
