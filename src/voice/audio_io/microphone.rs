//! Capture and processing share only the input gain, permission and level.
use super::{ActiveStream, audio_format};
use crate::voice::{
    denoise::{self, MakeUpGain},
    lifecycle::{MicrophoneGate, Transmission},
    opus::{FRAME_SAMPLES, SAMPLE_RATE},
};
use pipewire::{self as pw, properties::properties, spa};
use std::sync::{
    Arc,
    atomic::{AtomicU32, Ordering},
};
use tokio::sync::mpsc;

/// 10 ms hop at 48 kHz — exact frame size DPDFNet expects.
const DENOISE_HOP: usize = 480;

pub(super) struct MicrophoneInput {
    /// Input gain (`1.0` = 100%), applied after leveling. Stored as `f32::to_bits`.
    input_gain_bits: AtomicU32,
    gate: MicrophoneGate,
    /// Bumped whenever the user switches microphones so the leveler resets.
    device_generation: AtomicU32,
    /// Latest local mic RMS (`f32::to_bits`), read by `Speaking`.
    mic_rms_bits: AtomicU32,
}

impl MicrophoneInput {
    pub(super) fn new(input_volume_percent: u8, gate: MicrophoneGate) -> Self {
        Self {
            input_gain_bits: AtomicU32::new((f32::from(input_volume_percent) / 100.0).to_bits()),
            gate,
            device_generation: AtomicU32::new(0),
            mic_rms_bits: AtomicU32::new(0.0f32.to_bits()),
        }
    }

    pub(super) fn invalidate(&self) {
        self.gate.invalidate();
    }

    pub(super) fn switch_device(&self) {
        self.device_generation.fetch_add(1, Ordering::Relaxed);
        self.gate.invalidate();
    }

    pub fn set_input_volume(&self, percent: u8) {
        let gain = f32::from(percent) / 100.0;
        self.input_gain_bits
            .store(gain.to_bits(), Ordering::Relaxed);
    }

    pub fn mic_rms(&self) -> f64 {
        f64::from(f32::from_bits(self.mic_rms_bits.load(Ordering::Relaxed)))
    }
}

/// Per-call microphone DSP state owned by the mic encoder thread.
pub(in crate::voice) struct MicProcessor {
    leveler: MakeUpGain,
    device_generation: u32,
}

impl MicProcessor {
    pub(in crate::voice) fn new() -> Self {
        Self {
            leveler: MakeUpGain::new(DENOISE_HOP, SAMPLE_RATE),
            device_generation: 0,
        }
    }

    /// Make-up gain the leveler is currently applying.
    pub(in crate::voice) fn leveler_gain(&self) -> f32 {
        self.leveler.gain()
    }
}

pub(in crate::voice) struct MicFrame {
    samples: [f32; FRAME_SAMPLES],
    epoch: u32,
    device_generation: u32,
    captured: std::time::Instant,
    shared: Arc<MicrophoneInput>,
}

impl MicFrame {
    pub(in crate::voice) fn captured_at(&self) -> std::time::Instant {
        self.captured
    }

    pub(in crate::voice) fn input_gain(&self) -> f32 {
        f32::from_bits(self.shared.input_gain_bits.load(Ordering::Relaxed))
    }

    pub fn permission(&self) -> Transmission {
        Transmission::Mic(self.shared.gate.clone(), self.epoch)
    }

    pub fn current(&self) -> bool {
        self.epoch == self.shared.gate.epoch()
            && self.epoch.is_multiple_of(2)
            && self.captured.elapsed() < std::time::Duration::from_millis(100)
    }

    pub fn process(&mut self, processor: &mut MicProcessor) -> Option<[f32; FRAME_SAMPLES]> {
        self.process_with(processor, denoise::process_mic_frame)
    }

    pub(in crate::voice) fn process_with(
        &mut self,
        processor: &mut MicProcessor,
        mut denoise: impl FnMut(&mut [f32], u32) -> bool,
    ) -> Option<[f32; FRAME_SAMPLES]> {
        if !self.current() {
            return None;
        }
        if self.device_generation != processor.device_generation {
            processor.leveler.reset();
            processor.device_generation = self.device_generation;
        }
        for hop in self.samples.as_chunks_mut::<DENOISE_HOP>().0 {
            let denoised = denoise(hop, SAMPLE_RATE);
            processor.leveler.apply(hop, denoised);
        }
        if !self.current() {
            return None;
        }
        let input_gain = self.input_gain();
        if input_gain <= 0.0 {
            self.samples.fill(0.0);
        } else if (input_gain - 1.0).abs() > 1e-6 {
            for sample in &mut self.samples {
                *sample = soft_limit(*sample * input_gain);
            }
        }
        let power: f32 = self.samples.iter().map(|&s| s * s).sum();
        self.shared.mic_rms_bits.store(
            (power / FRAME_SAMPLES as f32).sqrt().to_bits(),
            Ordering::Relaxed,
        );
        Some(self.samples)
    }
}

/// Leaves samples within `[-0.90, 0.90]` untouched and smoothly compresses
/// peaks above `0.90` toward `0.99` so hot input volume never hard-clips.
#[inline]
fn soft_limit(sample: f32) -> f32 {
    const KNEE: f32 = 0.90;
    const HEADROOM: f32 = 0.09;
    let abs = sample.abs();
    if abs <= KNEE {
        sample
    } else {
        let excess = (abs - KNEE) / HEADROOM;
        sample.signum() * (KNEE + HEADROOM * excess.tanh())
    }
}

pub(super) fn open_mic_stream(
    core: &pw::core::CoreRc,
    target_object: Option<String>,
    shared: Arc<MicrophoneInput>,
    mic_tx: mpsc::Sender<MicFrame>,
    status: tokio::sync::watch::Sender<super::DeviceStatus>,
) -> Result<ActiveStream, pw::Error> {
    let mut props = properties! {
        *pw::keys::MEDIA_TYPE => "Audio",
        *pw::keys::MEDIA_CATEGORY => "Capture",
        *pw::keys::MEDIA_ROLE => "Communication",
        "node.name" => "lemon-microphone",
        "node.latency" => "480/48000",
    };
    if let Some(target) = target_object {
        props.insert("target.object", target);
    }

    let stream = pw::stream::StreamRc::new(core.clone(), "lemon-microphone", props)?;

    let mut samples = [0.0; FRAME_SAMPLES];
    let mut filled = 0;
    let mut epoch = 0;
    let listener = stream
        .add_local_listener::<()>()
        .state_changed(move |_, _, _, state| {
            status.send_modify(|s| s.input = Some(super::devices::available(state)));
        })
        .process(move |stream, _| {
            let Some(mut buffer) = stream.dequeue_buffer() else {
                return;
            };
            let Some(data) = buffer.datas_mut().first_mut() else {
                return;
            };
            let chunk = data.chunk();
            let start = chunk.offset() as usize;
            let end = start + chunk.size() as usize;
            let Some(bytes) = data.data().and_then(|d| d.get(start..end)) else {
                return;
            };

            let current = shared.gate.epoch();
            let device_generation = shared.device_generation.load(Ordering::Relaxed);
            if epoch != current {
                epoch = current;
                filled = 0;
            }
            if epoch % 2 != 0 {
                return;
            }
            for &bytes in bytes.as_chunks::<4>().0 {
                samples[filled] = f32::from_le_bytes(bytes).clamp(-1.0, 1.0);
                filled += 1;
                if filled == FRAME_SAMPLES {
                    filled = 0;
                    let _ = mic_tx.try_send(MicFrame {
                        samples,
                        epoch,
                        device_generation,
                        captured: std::time::Instant::now(),
                        shared: shared.clone(),
                    });
                }
            }
        })
        .register()?;

    let format = audio_format(1)?;
    let mut params = [spa::pod::Pod::from_bytes(&format).ok_or(pw::Error::CreationFailed)?];
    stream.connect(
        spa::utils::Direction::Input,
        None,
        pw::stream::StreamFlags::AUTOCONNECT | pw::stream::StreamFlags::MAP_BUFFERS,
        &mut params,
    )?;

    Ok(ActiveStream {
        _listener: listener,
        _stream: stream,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn frame(shared: &Arc<MicrophoneInput>, level: f32) -> MicFrame {
        let mut samples = [0.0f32; FRAME_SAMPLES];
        for (i, sample) in samples.iter_mut().enumerate() {
            *sample = level * (i as f32 * 0.05).sin() * std::f32::consts::SQRT_2;
        }
        MicFrame {
            samples,
            epoch: shared.gate.epoch(),
            device_generation: shared.device_generation.load(Ordering::Relaxed),
            captured: std::time::Instant::now(),
            shared: shared.clone(),
        }
    }

    fn rms(samples: &[f32]) -> f32 {
        (samples.iter().map(|s| s * s).sum::<f32>() / samples.len() as f32).sqrt()
    }

    #[test]
    fn input_volume_scales_output_after_leveling() {
        let gate = MicrophoneGate::new(false);
        let shared = Arc::new(MicrophoneInput::new(100, gate));
        let mut processor = MicProcessor::new();

        // Let the leveler settle at 100% input volume.
        let mut at_100 = [0.0f32; FRAME_SAMPLES];
        for _ in 0..200 {
            at_100 = frame(&shared, 0.03).process(&mut processor).unwrap();
        }
        let rms_100 = rms(&at_100);

        // Raising input volume to 200% must stay louder (not undone by the leveler).
        shared.set_input_volume(200);
        let mut at_200 = [0.0f32; FRAME_SAMPLES];
        for _ in 0..100 {
            at_200 = frame(&shared, 0.03).process(&mut processor).unwrap();
        }
        assert!(
            rms(&at_200) > rms_100 * 1.8,
            "200% ({}) should be ~2x 100% ({rms_100})",
            rms(&at_200)
        );

        // Lowering input volume to 50% must stay quieter.
        shared.set_input_volume(50);
        let at_50 = frame(&shared, 0.03).process(&mut processor).unwrap();
        assert!(
            (rms(&at_50) / rms_100 - 0.5).abs() < 0.05,
            "50% ({}) should be ~0.5x 100% ({rms_100})",
            rms(&at_50)
        );

        // 0% mutes cleanly and reports zero mic RMS.
        shared.set_input_volume(0);
        let at_0 = frame(&shared, 0.03).process(&mut processor).unwrap();
        assert!(at_0.iter().all(|&s| s == 0.0));
        assert_eq!(shared.mic_rms(), 0.0);
    }

    #[test]
    fn soft_limiter_preserves_normal_range_and_bounds_hot_peaks() {
        assert_eq!(soft_limit(0.5), 0.5);
        assert_eq!(soft_limit(-0.9), -0.9);
        assert!(soft_limit(0.95) > 0.90 && soft_limit(0.95) < 0.95);
        assert!(soft_limit(2.0) > 0.98 && soft_limit(2.0) <= 0.99);
        assert!(soft_limit(-2.0) < -0.98 && soft_limit(-2.0) >= -0.99);
    }

    #[test]
    fn switching_input_device_resets_leveler() {
        let gate = MicrophoneGate::new(false);
        let shared = Arc::new(MicrophoneInput::new(100, gate));
        let mut processor = MicProcessor::new();

        for _ in 0..200 {
            frame(&shared, 0.02).process(&mut processor).unwrap();
        }
        shared.switch_device();
        let next = frame(&shared, 0.1).process(&mut processor).unwrap();
        assert!(
            rms(&next) < 0.2,
            "leveler kept stale boost across device switch: {}",
            rms(&next)
        );
    }
}
