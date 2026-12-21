//! PipeWire voice audio engine:
//! - Captures the microphone via PipeWire (`48 kHz` mono F32LE), runs Lemon's
//!   `Dpdfnet` denoiser and make-up gain in 10 ms hops, applies input volume
//!   with soft limiting, measures local speaking RMS, and emits 20 ms F32LE
//!   frames for Opus encoding.
//! - Mixes all subscribed remote audio tracks (microphones + watched screen
//!   share audio) with per-track volume/mute/deafen, and plays them via
//!   PipeWire (`48 kHz` stereo F32LE).

mod devices;
mod microphone;
mod mixer;
use crate::audio::{muted_voice::MutedVoice, opus::SAMPLE_RATE};
use crate::{lifecycle::MicrophoneGate, types::TrackSid};
use devices::DeviceManager;
pub use devices::DeviceStatus;
use microphone::MicrophoneInput;
pub(crate) use microphone::{MicFrame, MicProcessor};
pub(crate) use mixer::PlaybackMixer;
use pipewire::{self as pw, properties::properties, spa};
use std::sync::Arc;
use tokio::sync::mpsc;
#[derive(Clone)]
struct Endpoints {
    input: Arc<MicrophoneInput>,
    mixer: Arc<PlaybackMixer>,
}

pub struct AudioEngine {
    devices: DeviceManager,
    endpoints: Endpoints,
}

impl AudioEngine {
    /// Starts PipeWire capture (when `capture_mic` is true) and speaker playout.
    /// Returns `(engine, mic_20ms_pcm_receiver)`.
    pub fn start(
        capture_mic: bool,
        input_device: Option<String>,
        output_device: Option<String>,
        input_volume_percent: u8,
        gate: MicrophoneGate,
        muted_voice: MutedVoice,
        mixer: Arc<PlaybackMixer>,
    ) -> Result<(Self, mpsc::Receiver<MicFrame>), String> {
        let endpoints = Endpoints {
            input: Arc::new(MicrophoneInput::new(
                input_volume_percent,
                gate,
                muted_voice,
            )),
            mixer,
        };
        let (mic_tx, mic_rx) = mpsc::channel(3);
        let devices = DeviceManager::start(
            capture_mic,
            input_device,
            output_device,
            endpoints.clone(),
            mic_tx,
        )?;
        Ok((Self { devices, endpoints }, mic_rx))
    }
    pub(crate) fn status(&self) -> DeviceStatus {
        self.devices.status()
    }
    pub fn set_input_volume(&self, percent: u8) {
        self.endpoints.input.set_input_volume(percent);
    }
    pub fn mic_rms(&self) -> f64 {
        self.endpoints.input.mic_rms()
    }
    pub fn set_input_device(&self, device: Option<String>) {
        self.endpoints.input.switch_device();
        self.devices.set_input_device(device);
    }
    pub fn set_output_device(&self, device: Option<String>) {
        self.devices.set_output_device(device);
    }
    pub fn set_track_gain(&self, sid: &TrackSid, gain: f64, enabled: bool) {
        self.endpoints.mixer.set_track_gain(sid, gain, enabled);
    }
    pub fn remove_remote_track(&self, sid: &TrackSid) {
        self.endpoints.mixer.remove_remote_track(sid);
    }
    pub(crate) fn playback(&self) -> Arc<PlaybackMixer> {
        self.endpoints.mixer.clone()
    }
}
struct ActiveStream {
    _listener: pw::stream::StreamListener<()>,
    _stream: pw::stream::StreamRc,
}

fn open_playout_stream(
    core: &pw::core::CoreRc,
    target_object: Option<String>,
    mixer: Arc<PlaybackMixer>,
    status: tokio::sync::watch::Sender<DeviceStatus>,
) -> Result<ActiveStream, pw::Error> {
    let mut props = properties! {
        *pw::keys::MEDIA_TYPE => "Audio",
        *pw::keys::MEDIA_CATEGORY => "Playback",
        *pw::keys::MEDIA_ROLE => "Communication",
        "node.name" => "lemon-voice-playback",
        "node.latency" => "480/48000",
        // PipeWire puts it on the client, not on a native stream's node, and
        // the share's audio leaves out the nodes carrying lemon's own.
        "application.process.id" => std::process::id().to_string(),
    };
    if let Some(target) = target_object {
        props.insert("target.object", target);
    }

    let stream = pw::stream::StreamRc::new(core.clone(), "lemon-voice-playback", props)?;

    let listener = stream
        .add_local_listener::<()>()
        .state_changed(move |_, _, _, state| {
            status.send_modify(|s| s.output = devices::available(state));
        })
        .process(move |stream, _| {
            let Some(mut buffer) = stream.dequeue_buffer() else {
                return;
            };
            let Some(data) = buffer.datas_mut().first_mut() else {
                return;
            };
            let stride = std::mem::size_of::<f32>() * 2; // stereo F32LE
            let Some(slice) = data.data() else {
                return;
            };
            let max_frames = slice.len() / stride;
            let n_frames = max_frames.min(480);
            let n_samples = n_frames * 2;
            let out_bytes = &mut slice[..n_frames * stride];

            let mut scratch = [0.0; 480 * 2];
            let mix = &mut scratch[..n_samples];
            mixer.mix(mix);

            let (out_chunks, _) = out_bytes.as_chunks_mut::<4>();
            for (chunk, &sample) in out_chunks.iter_mut().zip(mix.iter()) {
                *chunk = sample.clamp(-1.0, 1.0).to_le_bytes();
            }

            let chunk = data.chunk_mut();
            *chunk.offset_mut() = 0;
            *chunk.stride_mut() = stride as i32;
            *chunk.size_mut() = (n_frames * stride) as u32;
        })
        .register()?;

    let format = audio_format(2)?;
    let mut params = [spa::pod::Pod::from_bytes(&format).ok_or(pw::Error::CreationFailed)?];
    stream.connect(
        spa::utils::Direction::Output,
        None,
        pw::stream::StreamFlags::AUTOCONNECT
            | pw::stream::StreamFlags::MAP_BUFFERS
            | pw::stream::StreamFlags::RT_PROCESS,
        &mut params,
    )?;

    Ok(ActiveStream {
        _listener: listener,
        _stream: stream,
    })
}

fn audio_format(channels: u32) -> Result<Vec<u8>, pw::Error> {
    let mut info = spa::param::audio::AudioInfoRaw::new();
    info.set_format(spa::param::audio::AudioFormat::F32LE);
    info.set_rate(SAMPLE_RATE);
    info.set_channels(channels);
    let mut position = [0; spa::sys::SPA_AUDIO_MAX_CHANNELS as usize];
    if channels == 1 {
        position[0] = spa::sys::SPA_AUDIO_CHANNEL_MONO;
    } else {
        position[0] = spa::sys::SPA_AUDIO_CHANNEL_FL;
        position[1] = spa::sys::SPA_AUDIO_CHANNEL_FR;
    }
    info.set_position(position);
    let format = spa::pod::Value::Object(spa::pod::Object {
        type_: spa::utils::SpaTypes::ObjectParamFormat.as_raw(),
        id: spa::param::ParamType::EnumFormat.as_raw(),
        properties: info.into(),
    });
    spa::pod::serialize::PodSerializer::serialize(std::io::Cursor::new(Vec::new()), &format)
        .map(|(bytes, _)| bytes.into_inner())
        .map_err(|_| pw::Error::CreationFailed)
}
