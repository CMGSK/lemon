//! Runs the microphone through DPDFNet, 10 ms at a time, as WebRTC hands it
//! over.

use super::gain::MakeUpGain;
use super::model::Dpdfnet;
use super::stft::Stft;

/// WebRTC's float samples span the range of 16-bit ones.
const FLOAT_S16: f32 = 32768.0;

pub struct Denoiser {
    model: Dpdfnet,
    stft: Stft,
    gain: MakeUpGain,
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
            stopped: false,
        }
    }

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
        samples.iter_mut().for_each(|sample| *sample /= FLOAT_S16);
        let mut failed = None;
        self.stft.process(samples, |spectrum| {
            failed = self.model.enhance(spectrum).err();
        });
        self.gain.apply(samples);
        samples.iter_mut().for_each(|sample| *sample *= FLOAT_S16);
        if let Some(error) = failed {
            eprintln!("voice: noise suppression off: {error}");
            self.stopped = true;
        }
    }
}
