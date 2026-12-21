//! DPDFNet as an ONNX model: one frame's spectrum in, its enhanced spectrum
//! out, with the recurrent state carried between frames.

use std::path::Path;
use std::sync::Mutex;

use anyhow::Context as _;
use ort::environment::Environment;
use ort::memory::Allocator;
use ort::session::builder::{AutoDevicePolicy, GraphOptimizationLevel};
use ort::session::{IoBinding, ModelMetadata, Session};
use ort::value::Tensor;
use realfft::num_complex::Complex32;

pub struct Dpdfnet {
    session: Session,
    input: Tensor<f32>,
    /// Alternates which of two pre-allocated state buffers is read and which
    /// is written, so the recurrent state stays in place between hops.
    bindings: [IoBinding; 2],
    turn: usize,
    pub sample_rate: u32,
    /// The STFT window, in samples; the hop is half of it.
    pub window: usize,
}

impl Dpdfnet {
    pub fn load(path: &Path) -> anyhow::Result<Self> {
        let session = open_session(path)?;

        let (sample_rate, window, initial_state) = {
            let model_meta = session.metadata()?;
            let meta = Metadata(&model_meta);
            (
                meta.number("sample_rate")?,
                meta.number("n_fft")?,
                meta.initial_state()?,
            )
        };
        let bins = window / 2 + 1;

        anyhow::ensure!(
            session.inputs().len() == 2 && session.outputs().len() == 2,
            "expected 2 inputs and 2 outputs, got {} and {}",
            session.inputs().len(),
            session.outputs().len(),
        );
        let input_name = session.inputs()[0].name().to_owned();
        let state_in_name = session.inputs()[1].name().to_owned();
        let enhanced_name = session.outputs()[0].name().to_owned();
        let state_out_name = session.outputs()[1].name().to_owned();

        let allocator = Allocator::default();
        let input = Tensor::<f32>::new(&allocator, [1, 1, bins, 2])?;
        let mut enhanced = Tensor::<f32>::new(&allocator, [1, 1, bins, 2])?;
        let mut state_a = Tensor::<f32>::new(&allocator, [initial_state.len()])?;
        state_a
            .extract_tensor_mut()
            .1
            .copy_from_slice(&initial_state);
        let mut state_b = Tensor::<f32>::new(&allocator, [initial_state.len()])?;

        let mut bind_ab = session.create_binding()?;
        bind_ab.bind_input(&input_name, &input)?;
        bind_ab.bind_input(&state_in_name, &state_a)?;
        bind_ab.bind_output(&enhanced_name, &mut enhanced)?;
        bind_ab.bind_output(&state_out_name, &mut state_b)?;

        let mut bind_ba = session.create_binding()?;
        bind_ba.bind_input(&input_name, &input)?;
        bind_ba.bind_input(&state_in_name, &state_b)?;
        bind_ba.bind_output(&enhanced_name, &mut enhanced)?;
        bind_ba.bind_output(&state_out_name, &mut state_a)?;

        Ok(Self {
            session,
            input,
            bindings: [bind_ab, bind_ba],
            turn: 0,
            sample_rate,
            window,
        })
    }

    /// Replaces one frame's spectrum with its enhanced spectrum.
    pub fn enhance(&mut self, spectrum: &mut [Complex32]) -> anyhow::Result<()> {
        let (_, dst) = self.input.extract_tensor_mut();
        anyhow::ensure!(
            dst.len() == spectrum.len() * 2,
            "spectrum has {} bins, expected {}",
            spectrum.len(),
            dst.len() / 2,
        );
        let (pairs, _) = dst.as_chunks_mut::<2>();
        for (pair, bin) in pairs.iter_mut().zip(spectrum.iter()) {
            *pair = [bin.re, bin.im];
        }

        let binding = &mut self.bindings[self.turn];
        let outputs = self.session.run_binding(binding)?;
        let (_, enhanced) = outputs[0].try_extract_tensor::<f32>()?;
        let (pairs, _) = enhanced.as_chunks::<2>();
        for (bin, [re, im]) in spectrum.iter_mut().zip(pairs) {
            *bin = Complex32::new(*re, *im);
        }
        self.turn ^= 1;
        Ok(())
    }
}

fn open_session(path: &Path) -> anyhow::Result<Session> {
    let env = ort_env()?;
    let opt_path = path.with_extension("opt.onnx");
    // Reuse a previously graph-optimized model when present so startup skips
    // re-running ORT's full graph optimizer.
    if opt_path.is_file()
        && let Ok(session) = build_session(&env, &opt_path, GraphOptimizationLevel::Disable, None)
    {
        return Ok(session);
    }
    build_session(&env, path, GraphOptimizationLevel::All, Some(&opt_path))
        .or_else(|_| build_session(&env, path, GraphOptimizationLevel::All, None))
        .map_err(|error| anyhow::anyhow!("{error}"))
}

fn build_session(
    env: &Environment,
    path: &Path,
    opt_level: GraphOptimizationLevel,
    save_opt: Option<&Path>,
) -> ort::Result<Session> {
    // Each hop is 10 ms on the mic thread: one intra-op thread with spinning
    // off avoids waking helper threads, and flush-denormals-to-zero prevents
    // 10x-100x x86 subnormal stalls in GRU/RNN layers during silence.
    let mut builder = Session::builder(env)?
        .with_auto_device(AutoDevicePolicy::PreferCPU)?
        .with_optimization_level(opt_level)?
        .with_intra_threads(1)?
        .with_inter_threads(1)?
        .with_memory_pattern(true)?
        .with_config_entry("session.intra_op.allow_spinning", "0")?
        .with_config_entry("session.set_denormal_as_zero", "1")?;
    if let Some(opt_path) = save_opt {
        builder = builder.with_optimized_model_path(opt_path)?;
    }
    builder.commit_from_file(path)
}

fn ort_env() -> anyhow::Result<Environment> {
    static ENV: Mutex<Option<Environment>> = Mutex::new(None);
    let mut guard = ENV.lock().unwrap_or_else(|poison| poison.into_inner());
    if let Some(env) = guard.as_ref() {
        return Ok(env.clone());
    }
    let env = ort::init()
        .with_name("lemon")
        .with_telemetry(false)
        .build()?;
    *guard = Some(env.clone());
    Ok(env)
}

/// The model's custom metadata, which says how to frame audio for it and how
/// its state starts.
struct Metadata<'a>(&'a ModelMetadata<'a>);

impl Metadata<'_> {
    fn get(&self, key: &str) -> anyhow::Result<String> {
        self.0
            .custom(key)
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
        build_initial_state(
            self.number("state_size")?,
            &self.floats("erb_norm_init")?,
            self.number("erb_norm_state_size")?,
            &self.floats("spec_norm_init")?,
            self.number("spec_norm_state_size")?,
        )
    }
}

fn build_initial_state(
    state_size: usize,
    erb: &[f32],
    erb_size: usize,
    spec: &[f32],
    spec_size: usize,
) -> anyhow::Result<Vec<f32>> {
    anyhow::ensure!(
        erb.len() == erb_size && spec.len() == spec_size && erb.len() + spec.len() <= state_size,
        "the normalization state does not fit the model's state"
    );
    let mut state = vec![0.0; state_size];
    state[..erb.len()].copy_from_slice(erb);
    state[erb.len()..erb.len() + spec.len()].copy_from_slice(spec);
    Ok(state)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn initial_state_places_normalization_means_before_zeros() {
        let state = build_initial_state(6, &[1.0, 2.0], 2, &[3.0], 1).unwrap();
        assert_eq!(state, vec![1.0, 2.0, 3.0, 0.0, 0.0, 0.0]);
    }

    #[test]
    fn initial_state_rejects_mismatched_sizes() {
        assert!(build_initial_state(4, &[1.0, 2.0], 3, &[3.0], 1).is_err());
        assert!(build_initial_state(2, &[1.0, 2.0], 2, &[3.0], 1).is_err());
    }

    #[test]
    #[ignore = "needs the cached DPDFNet model"]
    fn enhances_spectra_and_carries_recurrent_state() {
        let path = dirs::cache_dir()
            .expect("cache dir")
            .join("lemon/models/dpdfnet2_48khz_hr.onnx");
        let mut model = Dpdfnet::load(&path).expect("load cached DPDFNet model");
        assert_eq!(model.sample_rate, 48_000);
        assert_eq!(model.window, 960);

        let bins = model.window / 2 + 1;
        let input: Vec<Complex32> = (0..bins)
            .map(|b| {
                Complex32::new(
                    0.2 / (1.0 + b as f32 * 0.05),
                    -0.1 / (1.0 + b as f32 * 0.05),
                )
            })
            .collect();

        // Run past the model's initial lookahead delay so non-zero outputs
        // emerge, then verify consecutive hops keep evolving across both
        // ping-pong IoBindings.
        let mut outputs = Vec::new();
        for _ in 0..8 {
            let mut frame = input.clone();
            model.enhance(&mut frame).expect("enhance hop");
            assert!(frame.iter().all(|c| c.re.is_finite() && c.im.is_finite()));
            outputs.push(frame);
        }

        let energy = |frame: &[Complex32]| frame.iter().map(|c| c.norm_sqr()).sum::<f32>();
        assert!(
            energy(&outputs[5]) > 0.0,
            "expected non-zero enhanced output"
        );
        assert_ne!(
            outputs[5], outputs[6],
            "recurrent state did not carry across turn"
        );
        assert_ne!(
            outputs[6], outputs[7],
            "recurrent state did not carry across alternating turn"
        );
    }
}
