//! How much the mic sounds like a voice: whether its vocal band repeats at a
//! pitch period. A held note does, however low the voice or however its
//! spectrum tilts; a fan, hiss or rumble does not.
//!
//! It listens over its own `43 ms`, long enough for three periods of a low
//! voice, where the denoiser's `20 ms` frames hold under two.

use std::f32::consts::TAU;
use std::ops::RangeInclusive;
use std::sync::Arc;

use realfft::num_complex::Complex32;
use realfft::{ComplexToReal, RealFftPlanner, RealToComplex};

/// Samples listened over at 48 kHz.
const FRAME: usize = 2048;
/// Padded so the autocorrelation out to the longest period does not wrap.
const FFT: usize = 4096;
/// Pitch periods looked for, in samples at 48 kHz: `400 Hz` down to `80 Hz`,
/// from a child's voice to a low one.
const PERIODS: RangeInclusive<usize> = 120..=600;
/// The vocal band whose repetition counts, `150..=3500 Hz` in `11.7 Hz` bins.
const BAND: RangeInclusive<usize> = 13..=299;
/// Bins either side averaged to flatten the band: `200 Hz`, so a spectrum
/// that tilts toward its low end reads as flat and only harmonics stand out.
const SPREAD: usize = 17;

pub(super) struct Voicing {
    forward: Arc<dyn RealToComplex<f32>>,
    inverse: Arc<dyn ComplexToReal<f32>>,
    /// The last `FRAME` samples heard.
    heard: Vec<f32>,
    window: Vec<f32>,
    /// The window's own autocorrelation over its energy, which tapers every
    /// frame's and is divided back out.
    window_correlation: Vec<f32>,
    frame: Vec<f32>,
    spectrum: Vec<Complex32>,
    flat: Vec<Complex32>,
    correlation: Vec<f32>,
    forward_scratch: Vec<Complex32>,
    inverse_scratch: Vec<Complex32>,
}

impl Voicing {
    pub(super) fn new() -> Self {
        let mut planner = RealFftPlanner::new();
        let forward = planner.plan_fft_forward(FFT);
        let inverse = planner.plan_fft_inverse(FFT);
        let window: Vec<f32> = (0..FRAME)
            .map(|n| 0.5 - 0.5 * (TAU * n as f32 / FRAME as f32).cos())
            .collect();
        let energy: f32 = window.iter().map(|w| w * w).sum();
        let window_correlation = (0..=*PERIODS.end())
            .map(|lag| {
                window[..FRAME - lag]
                    .iter()
                    .zip(&window[lag..])
                    .map(|(a, b)| a * b)
                    .sum::<f32>()
                    / energy
            })
            .collect();
        Self {
            heard: vec![0.0; FRAME],
            window,
            window_correlation,
            frame: forward.make_input_vec(),
            spectrum: forward.make_output_vec(),
            flat: inverse.make_input_vec(),
            correlation: inverse.make_output_vec(),
            forward_scratch: forward.make_scratch_vec(),
            inverse_scratch: inverse.make_scratch_vec(),
            forward,
            inverse,
        }
    }

    /// Takes the next hop of mic audio and says how much the last `43 ms`
    /// sound like a voice, from `0`, nothing repeats, to `1`, the band repeats
    /// exactly at some pitch period.
    pub(super) fn hear(&mut self, hop: &[f32]) -> f32 {
        let hop = &hop[hop.len().saturating_sub(FRAME)..];
        self.heard.copy_within(hop.len().., 0);
        self.heard[FRAME - hop.len()..].copy_from_slice(hop);
        for (out, (s, w)) in self
            .frame
            .iter_mut()
            .zip(self.heard.iter().zip(&self.window))
        {
            *out = s * w;
        }
        self.frame[FRAME..].fill(0.0);
        if self
            .forward
            .process_with_scratch(
                &mut self.frame,
                &mut self.spectrum,
                &mut self.forward_scratch,
            )
            .is_err()
        {
            return 0.0;
        }
        let spectrum = &self.spectrum;
        let power = |bin: usize| spectrum.get(bin).map_or(0.0, |c| c.norm_sqr());
        for (bin, out) in self.flat.iter_mut().enumerate() {
            let flat = if BAND.contains(&bin) {
                let near = bin.saturating_sub(SPREAD)..=bin + SPREAD;
                let average = near.clone().map(power).sum::<f32>() / near.count() as f32;
                if average > 0.0 {
                    power(bin) / average
                } else {
                    0.0
                }
            } else {
                0.0
            };
            *out = Complex32::new(flat, 0.0);
        }
        if self
            .inverse
            .process_with_scratch(
                &mut self.flat,
                &mut self.correlation,
                &mut self.inverse_scratch,
            )
            .is_err()
        {
            return 0.0;
        }
        let energy = self.correlation[0];
        if energy <= 0.0 {
            return 0.0;
        }
        PERIODS
            .map(|lag| self.correlation[lag] / energy / self.window_correlation[lag])
            .fold(0.0, f32::max)
            .min(1.0)
    }
}

#[cfg(test)]
pub(super) mod tests {
    use std::f32::consts::TAU;

    use super::{FRAME, Voicing};

    const RATE: f32 = 48_000.;

    /// Repeatable noise in `-1..1`.
    pub(in crate::audio::denoise) fn noise(seed: u32) -> impl FnMut() -> f32 {
        let mut state = seed;
        move || {
            state = state.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            (state >> 8) as f32 / (1u32 << 23) as f32 - 1.
        }
    }

    /// A voice at `pitch` Hz with harmonics falling 12 dB an octave and a
    /// little breath under it, `len` samples from sample `start`.
    pub(in crate::audio::denoise) fn voice(pitch: f32, start: usize, len: usize) -> Vec<f32> {
        let mut breath = noise(start as u32 + 7);
        (start..start + len)
            .map(|n| {
                let t = n as f32 / RATE;
                let tone: f32 = (1..40)
                    .map(|k| (TAU * pitch * k as f32 * t).sin() / (k * k) as f32)
                    .sum();
                tone + breath() * 0.02
            })
            .collect()
    }

    /// Noise through a one-pole low-pass at `pole`: `0` white, `0.7` tilted,
    /// `0.97` brown, `0.995` deep rumble.
    fn colored(pole: f32, seed: u32) -> Vec<f32> {
        let mut white = noise(seed);
        let mut last = 0.;
        (0..FRAME)
            .map(|_| {
                last = pole * last + white();
                last
            })
            .collect()
    }

    fn voicing(samples: &[f32]) -> f32 {
        Voicing::new().hear(samples)
    }

    #[test]
    fn voices_low_and_high_repeat() {
        for pitch in [80., 100., 120., 160., 220., 300., 400.] {
            for start in (0..10).map(|k| k * 977) {
                let v = voicing(&voice(pitch, start, FRAME));
                assert!(v > 0.55, "{pitch} Hz voice read as {v}");
            }
        }
    }

    #[test]
    fn noise_of_any_tilt_does_not() {
        for pole in [0., 0.7, 0.97, 0.995] {
            for seed in 1..40 {
                let v = voicing(&colored(pole, seed));
                assert!(v < 0.45, "noise at pole {pole} read as {v}");
            }
        }
    }
}
