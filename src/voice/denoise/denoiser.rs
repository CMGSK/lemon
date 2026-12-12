//! Runs the microphone through DPDFNet, 10 ms at a time, directly on
//! normalized `[-1.0, 1.0]` `f32` samples.

use super::gain::MakeUpGain;
use super::model::Dpdfnet;
use super::stft::Stft;

/// Digital silence threshold (mean square energy below `-100 dBFS`, e.g.
/// hardware-muted mic).
const SILENCE_ENERGY: f32 = 1e-10;
/// Number of consecutive silent 10 ms hops (120 ms) to flush through the STFT
/// and recurrent state before bypassing ONNX inference completely.
const SILENCE_TAIL_HOPS: u32 = 12;

pub struct Denoiser {
    model: Dpdfnet,
    stft: Stft,
    gain: MakeUpGain,
    silent_hops: u32,
    /// Set once something stops it, so it says why only once.
    stopped: bool,
}

impl Denoiser {
    pub fn new(model: Dpdfnet) -> Self {
        let stft = Stft::new(model.window);
        let gain = MakeUpGain::new(stft.hop(), model.sample_rate);
        Self {
            model,
            stft,
            gain,
            silent_hops: 0,
            stopped: false,
        }
    }

    /// Processes one 10 ms hop of normalized `[-1.0, 1.0]` audio in place.
    /// Leaves audio it can't take as it is: another sample rate or block
    /// size, or after the model failed.
    pub fn process(&mut self, samples: &mut [f32], sample_rate: u32) {
        if self.stopped {
            return;
        }
        if sample_rate != self.model.sample_rate || samples.len() != self.stft.hop() {
            eprintln!(
                "voice: noise suppression off: the mic is {} samples at {sample_rate} Hz, \
                 the model takes {} at {} Hz",
                samples.len(),
                self.stft.hop(),
                self.model.sample_rate,
            );
            self.stopped = true;
            return;
        }
        let energy = samples.iter().map(|&s| s * s).sum::<f32>() / samples.len() as f32;
        if energy <= SILENCE_ENERGY {
            if self.silent_hops >= SILENCE_TAIL_HOPS {
                samples.fill(0.0);
                return;
            }
            self.silent_hops += 1;
        } else {
            self.silent_hops = 0;
        }

        let mut failed = None;
        self.stft.process(samples, |spectrum| {
            failed = self.model.enhance(spectrum).err();
        });
        self.gain.apply(samples);
        if let Some(error) = failed {
            eprintln!("voice: noise suppression off: {error}");
            self.stopped = true;
        }
    }
}
