//! Runs the microphone through DPDFNet, 10 ms at a time, directly on
//! normalized `[-1.0, 1.0]` `f32` samples.

use super::model::Dpdfnet;
use super::stft::Stft;
use super::vocal_guard::VocalGuard;

/// Digital silence threshold (mean square energy below `-100 dBFS`, e.g.
/// hardware-muted mic).
const SILENCE_ENERGY: f32 = 1e-10;
/// Number of consecutive silent 10 ms hops (120 ms) to flush through the STFT
/// and recurrent state before bypassing ONNX inference completely.
const SILENCE_TAIL_HOPS: u32 = 12;

pub struct Denoiser {
    model: Dpdfnet,
    stft: Stft,
    vocal_guard: VocalGuard,
    silent_hops: u32,
    /// Set once something stops it, so it says why only once.
    stopped: bool,
}

impl Denoiser {
    pub fn new(model: Dpdfnet) -> Self {
        let stft = Stft::new(model.window);
        let vocal_guard = VocalGuard::new(model.window);
        Self {
            model,
            stft,
            vocal_guard,
            silent_hops: 0,
            stopped: false,
        }
    }

    /// Processes one 10 ms hop of normalized `[-1.0, 1.0]` audio in place.
    /// Returns `true` if DPDFNet processed the hop, or `false` if it passed
    /// through untouched (another sample rate/block size, or after a failure).
    /// When `preserve_vocals` is `true` (`Natural` mode), `VocalGuard` blends
    /// phase-aligned dry signal back in when loud sustained vocal bursts are
    /// aggressively muted by the model.
    pub fn process(
        &mut self,
        samples: &mut [f32],
        sample_rate: u32,
        preserve_vocals: bool,
    ) -> bool {
        if self.stopped {
            return false;
        }
        if sample_rate != self.model.sample_rate || samples.len() != self.stft.hop() {
            tracing::warn!(
                "voice: noise suppression off: the mic is {} samples at {sample_rate} Hz, \
                 the model takes {} at {} Hz",
                samples.len(),
                self.stft.hop(),
                self.model.sample_rate,
            );
            self.stopped = true;
            return false;
        }
        let energy = samples.iter().map(|&s| s * s).sum::<f32>() / samples.len() as f32;
        if energy <= SILENCE_ENERGY {
            if self.silent_hops >= SILENCE_TAIL_HOPS {
                self.vocal_guard.reset_transient();
                samples.fill(0.0);
                return true;
            }
            self.silent_hops += 1;
        } else {
            self.silent_hops = 0;
        }

        if preserve_vocals {
            self.vocal_guard.hear(samples);
        }
        let mut failed = None;
        self.stft.process(samples, |spectrum| {
            self.vocal_guard.push_dry(spectrum);
            match self.model.enhance(spectrum) {
                Ok(()) => {
                    if preserve_vocals {
                        self.vocal_guard.apply(spectrum);
                    } else {
                        self.vocal_guard.reset_transient();
                    }
                }
                Err(error) => failed = Some(error),
            }
        });
        if let Some(error) = failed {
            tracing::warn!("voice: noise suppression off: {error}");
            self.stopped = true;
            return false;
        }
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    #[ignore = "needs the cached DPDFNet model"]
    fn denoiser_rescues_breathy_vocal_burst_while_suppressing_room_noise() {
        let path = dirs::cache_dir()
            .expect("cache dir")
            .join("lemon/models/dpdfnet2_48khz_hr.onnx");
        let model = Dpdfnet::load(&path).expect("load cached DPDFNet model");
        let mut denoiser = Denoiser::new(model);
        let hop = 480;

        let mut rng = 0x1234_5678u32;
        let mut next_noise = || {
            rng = rng.wrapping_mul(1664525).wrapping_add(1013904223);
            ((rng >> 8) as f32 / (1u32 << 24) as f32) * 2.0 - 1.0
        };
        // Simple 1-pole low-pass so synthetic noise sits in the vocal band
        // (like breathy vocal bursts / room hum rather than pure 24 kHz hiss).
        let mut lp = 0.0f32;
        let mut vocal_noise = || {
            lp += (next_noise() - lp) * 0.22;
            lp
        };

        // 1. 400 ms of quiet room noise (-42 dBFS) -> must stay suppressed.
        let mut room_in = 0.0f64;
        let mut room_out = 0.0f64;
        for frame in 0..40 {
            let mut buf: Vec<f32> = (0..hop).map(|_| vocal_noise() * 0.015).collect();
            if frame >= 15 {
                room_in += buf.iter().map(|&s| (s * s) as f64).sum::<f64>();
            }
            assert!(denoiser.process(&mut buf, 48_000, true));
            if frame >= 15 {
                room_out += buf.iter().map(|&s| (s * s) as f64).sum::<f64>();
            }
        }
        let room_db = 10.0 * (room_out / room_in.max(1e-12)).log10();

        // 2. 500 ms breathy vocal burst (5 Hz modulation, ~-16 dBFS).
        // Without VocalGuard, DPDFNet crushed this by -82 dB.
        let mut burst_in = 0.0f64;
        let mut burst_out = 0.0f64;
        for frame in 0..50 {
            let phase = (frame as f32 * 0.01 * 5.0 * std::f32::consts::TAU).sin();
            let env = 0.14 + 0.14 * phase.max(0.0);
            let mut buf: Vec<f32> = (0..hop).map(|_| vocal_noise() * env).collect();
            if frame >= 10 {
                burst_in += buf.iter().map(|&s| (s * s) as f64).sum::<f64>();
            }
            assert!(denoiser.process(&mut buf, 48_000, true));
            if frame >= 10 {
                burst_out += buf.iter().map(|&s| (s * s) as f64).sum::<f64>();
            }
        }
        let burst_db = 10.0 * (burst_out / burst_in.max(1e-12)).log10();

        println!(
            "room noise attenuation: {room_db:.1} dB; breathy vocal burst attenuation: {burst_db:.1} dB"
        );
        assert!(
            room_db < -25.0,
            "room noise should stay strongly suppressed, got {room_db:.1} dB"
        );
        assert!(
            burst_db > -10.0,
            "breathy vocal burst should be rescued in Natural mode, got {burst_db:.1} dB"
        );
    }
}
