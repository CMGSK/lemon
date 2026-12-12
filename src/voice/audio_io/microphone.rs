//! Capture and processing share only the input gain, permission and level.
use super::{ActiveStream, audio_format};
use crate::voice::{
    denoise,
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
    /// Input gain (`1.0` = 100%). Stored as `f32::to_bits`.
    input_gain_bits: AtomicU32,
    gate: MicrophoneGate,
    /// Latest local mic RMS (`f32::to_bits`), read by `Speaking`.
    mic_rms_bits: AtomicU32,
}
impl MicrophoneInput {
    pub(super) fn new(input_volume_percent: u8, gate: MicrophoneGate) -> Self {
        Self {
            input_gain_bits: AtomicU32::new((f32::from(input_volume_percent) / 100.0).to_bits()),
            gate,
            mic_rms_bits: AtomicU32::new(0.0f32.to_bits()),
        }
    }
    pub(super) fn invalidate(&self) {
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
pub(in crate::voice) struct MicFrame {
    samples: [f32; FRAME_SAMPLES],
    epoch: u32,
    captured: std::time::Instant,
    shared: Arc<MicrophoneInput>,
}

impl MicFrame {
    pub fn permission(&self) -> Transmission {
        Transmission::Mic(self.shared.gate.clone(), self.epoch)
    }
    pub fn current(&self) -> bool {
        self.epoch == self.shared.gate.epoch()
            && self.epoch.is_multiple_of(2)
            && self.captured.elapsed() < std::time::Duration::from_millis(100)
    }

    pub fn process(&mut self) -> Option<[i16; FRAME_SAMPLES]> {
        if !self.current() {
            return None;
        }
        for hop in self.samples.as_chunks_mut::<DENOISE_HOP>().0 {
            denoise::process_mic_frame(hop, SAMPLE_RATE);
        }
        if !self.current() {
            return None;
        }
        let power = self
            .samples
            .iter()
            .map(|s| (s / 32768.0).powi(2))
            .sum::<f32>();
        self.shared.mic_rms_bits.store(
            (power / FRAME_SAMPLES as f32).sqrt().to_bits(),
            Ordering::Relaxed,
        );
        Some(self.samples.map(|s| s.clamp(-32768.0, 32767.0) as i16))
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

            let gain = f32::from_bits(shared.input_gain_bits.load(Ordering::Relaxed));
            let current = shared.gate.epoch();
            if epoch != current {
                epoch = current;
                filled = 0;
            }
            if epoch % 2 != 0 {
                return;
            }
            for &bytes in bytes.as_chunks::<4>().0 {
                samples[filled] = (f32::from_le_bytes(bytes) * gain).clamp(-1.0, 1.0) * 32768.0;
                filled += 1;
                if filled == FRAME_SAMPLES {
                    filled = 0;
                    let _ = mic_tx.try_send(MicFrame {
                        samples,
                        epoch,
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
