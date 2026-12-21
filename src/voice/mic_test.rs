//! Local microphone test & loopback for Settings → Voice.
//!
//! Runs the exact same PipeWire capture, DPDFNet + `VocalGuard`, `MakeUpGain`,
//! input volume, and playout mixer as a live call so users can see their level
//! and hear `Off` / `Natural` / `Strong` noise suppression without joining a
//! voice channel.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Instant;

use super::audio_io::{AudioEngine, MicProcessor, PlaybackMixer};
use super::denoise;
use super::lifecycle::{MicrophoneGate, Worker};
use super::opus::{FRAME_SAMPLES, SAMPLE_RATE};
use super::playback;
use super::types::TrackSid;
use crate::voice::AudioSettings;

const LOOPBACK_TRACK: &str = "lemon-mic-test-loopback";
// Enough 20 ms frames to fill a wide settings window with bars.
const PEAK_HISTORY: usize = 256;

#[derive(Clone, Copy)]
pub(crate) struct MicMeterFrame {
    pub(crate) captured_at: Instant,
    pub(crate) peak: f32,
    /// Peak with noise suppression bypassed, at the same leveler gain and
    /// input volume, so it matches `peak` wherever nothing was removed.
    pub(crate) raw_peak: f32,
    pub(crate) rms: f32,
    /// RMS with noise suppression bypassed, scaled like `raw_peak`.
    pub(crate) raw_rms: f32,
}

pub(crate) struct MicTrace {
    pub(crate) frames: [Option<MicMeterFrame>; PEAK_HISTORY],
    /// Sequence number of the newest frame; each older frame counts down by one.
    pub(crate) newest: i64,
}

impl MicTrace {
    pub(crate) const FRAMES_PER_SECOND: f64 = SAMPLE_RATE as f64 / FRAME_SAMPLES as f64;

    /// Frames oldest to newest, each with its sequence number.
    pub(crate) fn sequenced(&self) -> impl Iterator<Item = (i64, &MicMeterFrame)> {
        let oldest = self.newest + 1 - PEAK_HISTORY as i64;
        (oldest..)
            .zip(&self.frames)
            .filter_map(|(seq, frame)| Some((seq, frame.as_ref()?)))
    }
}

struct MeterHistory {
    samples: [Option<MicMeterFrame>; PEAK_HISTORY],
    next: usize,
    pushed: i64,
}

impl MeterHistory {
    fn new() -> Self {
        Self {
            samples: [None; PEAK_HISTORY],
            next: 0,
            pushed: 0,
        }
    }

    fn push(&mut self, frame: MicMeterFrame) {
        self.samples[self.next] = Some(frame);
        self.next = (self.next + 1) % PEAK_HISTORY;
        self.pushed += 1;
    }

    fn trace(&self) -> MicTrace {
        let mut frames = self.samples;
        frames.rotate_left(self.next);
        MicTrace {
            frames,
            newest: self.pushed - 1,
        }
    }
}

/// Running local mic test session. Stops capture and loopback automatically
/// when dropped.
pub struct MicTest {
    stop: Arc<AtomicBool>,
    gate: MicrophoneGate,
    mixer: Arc<PlaybackMixer>,
    history: Arc<Mutex<MeterHistory>>,
    settings: AudioSettings,
    engine: AudioEngine,
    _worker: Worker,
}

impl MicTest {
    pub fn start(
        runtime: &tokio::runtime::Handle,
        settings: AudioSettings,
    ) -> Result<Self, String> {
        denoise::enable(runtime);
        let gate = MicrophoneGate::new(false);
        let mixer = Arc::new(PlaybackMixer::default());
        let loopback_sid = TrackSid::from(LOOPBACK_TRACK);
        mixer.set_track_gain(&loopback_sid, playback::gain(settings.output.volume), true);

        let (engine, mut pcm_rx) = AudioEngine::start(
            true,
            settings.input.device.clone(),
            settings.output.device.clone(),
            settings.input.volume,
            gate.clone(),
            Default::default(),
            mixer.clone(),
        )?;

        let stop = Arc::new(AtomicBool::new(false));
        let history = Arc::new(Mutex::new(MeterHistory::new()));

        let worker_stop = stop.clone();
        let worker_mixer = mixer.clone();
        let worker_history = history.clone();
        let thread = std::thread::Builder::new()
            .name("lemon-mic-test".into())
            .spawn(move || {
                let mut processor = MicProcessor::new();
                let mut denoiser = denoise::PreviewDenoiser::default();
                let mut stereo = [0i16; FRAME_SAMPLES * 2];
                while !worker_stop.load(Ordering::Acquire) {
                    let Some(mut frame) = pcm_rx.blocking_recv() else {
                        break;
                    };
                    let (mut raw_peak, mut raw_power) = (0.0f32, 0.0f32);
                    let Some(pcm) = frame.process_with(&mut processor, |samples, rate| {
                        for &sample in samples.iter() {
                            raw_peak = raw_peak.max(sample.abs());
                            raw_power += sample * sample;
                        }
                        denoiser.process(samples, rate)
                    }) else {
                        continue;
                    };

                    if worker_stop.load(Ordering::Acquire) {
                        break;
                    }
                    let raw_gain = processor.leveler_gain() * frame.input_gain();
                    let mut peak = 0.0f32;
                    let mut power = 0.0f32;
                    for (pair, &sample) in stereo.as_chunks_mut::<2>().0.iter_mut().zip(pcm.iter())
                    {
                        let q = (sample.clamp(-1.0, 1.0) * 32767.0).round() as i16;
                        *pair = [q; 2];
                        peak = peak.max(sample.abs());
                        power += sample * sample;
                    }
                    worker_mixer.push_remote_pcm(&loopback_sid, &stereo);
                    if let Ok(mut history) = worker_history.lock() {
                        history.push(MicMeterFrame {
                            captured_at: frame.captured_at(),
                            peak: peak.min(1.),
                            raw_peak: (raw_peak * raw_gain).min(1.),
                            rms: (power / FRAME_SAMPLES as f32).sqrt(),
                            raw_rms: ((raw_power / FRAME_SAMPLES as f32).sqrt() * raw_gain).min(1.),
                        });
                    }
                }
            })
            .map_err(|e| e.to_string())?;

        Ok(Self {
            stop,
            gate,
            mixer,
            history,
            settings,
            engine,
            _worker: Worker::new(thread),
        })
    }

    /// Peak and RMS for each processed frame, oldest to newest.
    pub(crate) fn trace(&self) -> Option<MicTrace> {
        Some(self.history.lock().ok()?.trace())
    }

    pub(crate) fn devices_ready(&self) -> (bool, bool) {
        let status = self.engine.status();
        (status.input == Some(true), status.output)
    }

    /// Applies updated audio settings live without restarting the test.
    pub fn apply_settings(&mut self, settings: &AudioSettings) {
        if settings.input.device != self.settings.input.device {
            self.engine.set_input_device(settings.input.device.clone());
            if let Ok(mut history) = self.history.lock() {
                *history = MeterHistory::new();
            }
        }
        if settings.output.device != self.settings.output.device {
            self.engine
                .set_output_device(settings.output.device.clone());
        }
        if settings.input.volume != self.settings.input.volume {
            self.engine.set_input_volume(settings.input.volume);
        }
        if settings.output.volume != self.settings.output.volume {
            let sid = TrackSid::from(LOOPBACK_TRACK);
            self.mixer
                .set_track_gain(&sid, playback::gain(settings.output.volume), true);
        }
        self.settings.clone_from(settings);
    }
}

impl Drop for MicTest {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Release);
        self.gate.set_muted(true);
        self.mixer.set_deafened(true);
    }
}

#[cfg(test)]
mod tests {
    use std::time::{Duration, Instant};

    use super::{MeterHistory, MicMeterFrame, PEAK_HISTORY};

    #[test]
    fn trace_keeps_new_samples_at_the_right_edge_after_wrapping() {
        let mut history = MeterHistory::new();
        let start = Instant::now();
        history.push(MicMeterFrame {
            captured_at: start,
            peak: 0.3,
            raw_peak: 0.3,
            rms: 0.1,
            raw_rms: 0.1,
        });
        assert_eq!(history.trace().frames[PEAK_HISTORY - 1].unwrap().peak, 0.3);
        for sample in 0..PEAK_HISTORY {
            history.push(MicMeterFrame {
                captured_at: start + Duration::from_millis(sample as u64 * 20),
                peak: 0.3,
                raw_peak: 0.3,
                rms: 0.1,
                raw_rms: 0.1,
            });
        }
        assert_eq!(
            history.trace().frames.map(|peak| peak.unwrap().captured_at),
            std::array::from_fn(|sample| start + Duration::from_millis(sample as u64 * 20))
        );
    }
}
