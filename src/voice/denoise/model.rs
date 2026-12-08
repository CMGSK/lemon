//! DPDFNet as an ONNX model: one frame's spectrum in, its enhanced spectrum
//! out, with the recurrent state carried between frames.

use std::path::Path;
use std::sync::Arc;

use anyhow::Context as _;
use realfft::num_complex::Complex32;
use tract_onnx::pb::ModelProto;
use tract_onnx::prelude::*;

pub struct Dpdfnet {
    model: Arc<TypedRunnableModel>,
    state: Vec<f32>,
    pub sample_rate: u32,
    /// The STFT window, in samples; the hop is half of it.
    pub window: usize,
}

impl Dpdfnet {
    pub fn load(path: &Path) -> anyhow::Result<Self> {
        let onnx = tract_onnx::onnx();
        let proto = onnx.proto_model_for_path(path)?;
        let meta = Metadata(&proto);
        let window: usize = meta.number("n_fft")?;
        let state = meta.initial_state()?;
        let model = onnx
            .model_for_proto_model(&proto)?
            .with_input_fact(0, f32::fact([1, 1, window / 2 + 1, 2]).into())?
            .with_input_fact(1, f32::fact([state.len()]).into())?
            .into_optimized()?
            .into_runnable()?;
        Ok(Self {
            model,
            state,
            sample_rate: meta.number("sample_rate")?,
            window,
        })
    }

    /// Replaces one frame's spectrum with its enhanced spectrum.
    pub fn enhance(&mut self, spectrum: &mut [Complex32]) -> TractResult<()> {
        let bins: Vec<f32> = spectrum.iter().flat_map(|bin| [bin.re, bin.im]).collect();
        let outputs = self.model.run(tvec![
            Tensor::from_shape(&[1, 1, spectrum.len(), 2], &bins)?.into(),
            Tensor::from_shape(&[self.state.len()], &self.state)?.into(),
        ])?;
        let enhanced = outputs[0].try_as_plain_ram()?;
        let (pairs, _) = enhanced.as_slice::<f32>()?.as_chunks::<2>();
        for (bin, [re, im]) in spectrum.iter_mut().zip(pairs) {
            *bin = Complex32::new(*re, *im);
        }
        self.state
            .copy_from_slice(outputs[1].try_as_plain_ram()?.as_slice::<f32>()?);
        Ok(())
    }
}

/// The model's custom metadata, which says how to frame audio for it and how
/// its state starts.
struct Metadata<'a>(&'a ModelProto);

impl Metadata<'_> {
    fn get(&self, key: &str) -> anyhow::Result<&str> {
        self.0
            .metadata_props
            .iter()
            .find(|prop| prop.key == key)
            .map(|prop| prop.value.as_str())
            .with_context(|| format!("no {key} in the model's metadata"))
    }

    fn number<T: std::str::FromStr>(&self, key: &str) -> anyhow::Result<T> {
        self.get(key)?
            .parse()
            .ok()
            .with_context(|| format!("{key} is not a number"))
    }

    fn floats(&self, key: &str) -> anyhow::Result<Vec<f32>> {
        self.get(key)?
            .split(',')
            .map(|value| {
                value
                    .trim()
                    .parse()
                    .with_context(|| format!("{key}: {value}"))
            })
            .collect()
    }

    /// Zeros, but for the running ERB and spectrum normalizations at the
    /// start, which begin at their trained means.
    fn initial_state(&self) -> anyhow::Result<Vec<f32>> {
        let mut state = vec![0.0; self.number("state_size")?];
        let erb = self.floats("erb_norm_init")?;
        let spec = self.floats("spec_norm_init")?;
        anyhow::ensure!(
            erb.len() == self.number::<usize>("erb_norm_state_size")?
                && spec.len() == self.number::<usize>("spec_norm_state_size")?
                && erb.len() + spec.len() <= state.len(),
            "the normalization state does not fit the model's state"
        );
        state[..erb.len()].copy_from_slice(&erb);
        state[erb.len()..erb.len() + spec.len()].copy_from_slice(&spec);
        Ok(state)
    }
}
