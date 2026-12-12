//! A streaming short-time Fourier transform: each hop of audio in comes out
//! one hop later, after its spectrum was changed in between.

use std::f32::consts::FRAC_PI_2;
use std::sync::Arc;

use realfft::num_complex::Complex32;
use realfft::{ComplexToReal, RealFftPlanner, RealToComplex};

/// Half-overlapping frames of `window` samples, each under a Vorbis window
/// on the way in and again on the way out, which sums back to the input.
pub struct Stft {
    window: Vec<f32>,
    /// Pre-scaled synthesis window (`window[i] / n`) to avoid multiplying by
    /// `1 / n` on every sample during overlap-add.
    synth_window: Vec<f32>,
    forward: Arc<dyn RealToComplex<f32>>,
    inverse: Arc<dyn ComplexToReal<f32>>,
    /// Pre-allocated FFT scratch buffers so `process` performs zero heap
    /// allocations on the 100 Hz mic audio path.
    forward_scratch: Vec<Complex32>,
    inverse_scratch: Vec<Complex32>,
    /// The last `window` samples in.
    input: Vec<f32>,
    /// The overlapping frames out, not yet complete past the first hop.
    output: Vec<f32>,
    frame: Vec<f32>,
    spectrum: Vec<Complex32>,
}

impl Stft {
    pub fn new(window: usize) -> Self {
        let mut planner = RealFftPlanner::new();
        let forward = planner.plan_fft_forward(window);
        let inverse = planner.plan_fft_inverse(window);
        let spectrum = forward.make_output_vec();
        let forward_scratch = forward.make_scratch_vec();
        let inverse_scratch = inverse.make_scratch_vec();
        let win = vorbis(window);
        let scale = 1.0 / window as f32;
        let synth_window = win.iter().map(|&w| w * scale).collect();
        Self {
            window: win,
            synth_window,
            forward,
            inverse,
            forward_scratch,
            inverse_scratch,
            input: vec![0.0; window],
            output: vec![0.0; window],
            frame: vec![0.0; window],
            spectrum,
        }
    }

    pub fn hop(&self) -> usize {
        self.window.len() / 2
    }

    /// Takes the next hop of audio and replaces it with the hop that came
    /// out, after `change` has rewritten the spectrum of the latest frame.
    pub fn process(&mut self, hop: &mut [f32], change: impl FnOnce(&mut [Complex32])) {
        let n = self.window.len();
        debug_assert_eq!(hop.len(), n / 2);
        self.input.copy_within(hop.len().., 0);
        self.input[n - hop.len()..].copy_from_slice(hop);
        for ((frame, &input), &window) in self.frame.iter_mut().zip(&self.input).zip(&self.window) {
            *frame = input * window;
        }
        self.forward
            .process_with_scratch(
                &mut self.frame,
                &mut self.spectrum,
                &mut self.forward_scratch,
            )
            .expect("the buffers match the plan");

        change(&mut self.spectrum);

        // A real signal's DC and Nyquist bins have no imaginary part.
        self.spectrum[0].im = 0.0;
        if let Some(last) = self.spectrum.last_mut() {
            last.im = 0.0;
        }
        self.inverse
            .process_with_scratch(
                &mut self.spectrum,
                &mut self.frame,
                &mut self.inverse_scratch,
            )
            .expect("the buffers match the plan");
        self.output.copy_within(hop.len().., 0);
        self.output[n - hop.len()..].fill(0.0);
        for ((output, &frame), &window) in self
            .output
            .iter_mut()
            .zip(&self.frame)
            .zip(&self.synth_window)
        {
            *output += frame * window;
        }
        hop.copy_from_slice(&self.output[..hop.len()]);
    }
}

/// Its square and its square half a window over sum to one.
fn vorbis(window: usize) -> Vec<f32> {
    let half = window as f32 / 2.0;
    (0..window)
        .map(|i| {
            let s = (FRAC_PI_2 * (i as f32 + 0.5) / half).sin();
            (FRAC_PI_2 * s * s).sin()
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_unchanged_spectrum_gives_the_input_back_one_hop_later() {
        let mut stft = Stft::new(960);
        let hop = stft.hop();
        let input: Vec<f32> = (0..hop * 10).map(|i| (i as f32 * 0.01).sin()).collect();
        let mut output = Vec::new();
        for chunk in input.chunks(hop) {
            let mut chunk = chunk.to_vec();
            stft.process(&mut chunk, |_| {});
            output.extend(chunk);
        }
        for (out, expected) in output[hop..].iter().zip(&input) {
            assert!((out - expected).abs() < 1e-4, "{out} != {expected}");
        }
    }
}
