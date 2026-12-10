//! PipeWire voice audio engine:
//! - Captures the microphone via PipeWire (`48 kHz` mono F32LE), applies input
//!   volume, runs Lemon's `Dpdfnet` denoiser in 10 ms hops, measures local
//!   speaking RMS, and emits 20 ms S16LE frames for Opus encoding.
//! - Mixes all subscribed remote audio tracks (microphones + watched screen
//!   share audio) with per-track volume/mute/deafen, and plays them via
//!   PipeWire (`48 kHz` stereo F32LE).

use std::cell::RefCell;
use std::collections::{HashMap, VecDeque};
use std::rc::Rc;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::{Arc, Mutex};

use pipewire as pw;
use pw::properties::properties;
use pw::spa;
use pw::types::ObjectType;
use tokio::sync::mpsc;

use super::denoise;
use super::opus::{FRAME_SAMPLES, SAMPLE_RATE};
use crate::voice::types::TrackSid;

/// 10 ms hop at 48 kHz — exact frame size DPDFNet expects.
const DENOISE_HOP: usize = 480;
/// Maximum buffered stereo samples per remote track (~200 ms at 48 kHz stereo)
/// before older samples are trimmed to bound latency.
const MAX_TRACK_BUFFER_SAMPLES: usize = (SAMPLE_RATE as usize / 5) * 2;
/// Pre-buffer target (~40 ms) on a freshly started remote track before playout.
const JITTER_PREFILL_SAMPLES: usize = (SAMPLE_RATE as usize / 25) * 2;

struct TrackPlayback {
    queue: VecDeque<f32>,
    primed: bool,
    gain: f32,
    enabled: bool,
}

impl Default for TrackPlayback {
    fn default() -> Self {
        Self {
            queue: VecDeque::with_capacity(MAX_TRACK_BUFFER_SAMPLES),
            primed: false,
            gain: 1.0,
            enabled: true,
        }
    }
}

struct SharedAudioState {
    tracks: Mutex<HashMap<TrackSid, TrackPlayback>>,
    /// Input gain (`1.0` = 100%). Stored as `f32::to_bits`.
    input_gain_bits: AtomicU32,
    mic_muted: AtomicBool,
    /// Latest local mic RMS (`f32::to_bits`), read by `Speaking`.
    mic_rms_bits: AtomicU32,
}

enum Control {
    SetInputDevice(Option<String>),
    SetOutputDevice(Option<String>),
    Stop,
}

/// Handle to the running PipeWire mic + speaker engine. Dropping it stops the
/// PipeWire mainloop cleanly.
pub struct AudioEngine {
    shared: Arc<SharedAudioState>,
    control: pw::channel::Sender<Control>,
}

impl AudioEngine {
    /// Starts PipeWire capture (when `capture_mic` is true) and speaker playout.
    /// Returns `(engine, mic_20ms_pcm_receiver)`.
    pub fn start(
        capture_mic: bool,
        input_device: Option<String>,
        output_device: Option<String>,
        input_volume_percent: u8,
    ) -> Result<(Self, mpsc::Receiver<Vec<i16>>), String> {
        let shared = Arc::new(SharedAudioState {
            tracks: Mutex::new(HashMap::new()),
            input_gain_bits: AtomicU32::new((f32::from(input_volume_percent) / 100.0).to_bits()),
            mic_muted: AtomicBool::new(false),
            mic_rms_bits: AtomicU32::new(0.0f32.to_bits()),
        });
        let (mic_tx, mic_rx) = mpsc::channel(32);
        let (control, control_rx) = pw::channel::channel();
        let (ready_tx, ready_rx) = std::sync::mpsc::channel();

        let shared_thread = shared.clone();
        std::thread::Builder::new()
            .name("lemon-pipewire-audio".into())
            .spawn(move || {
                run_audio_thread(
                    capture_mic,
                    input_device,
                    output_device,
                    shared_thread,
                    mic_tx,
                    control_rx,
                    ready_tx,
                );
            })
            .map_err(|e| e.to_string())?;

        ready_rx
            .recv()
            .map_err(|_| "PipeWire audio thread exited early".to_owned())??;

        Ok((Self { shared, control }, mic_rx))
    }

    pub fn set_input_volume(&self, percent: u8) {
        let gain = f32::from(percent) / 100.0;
        self.shared
            .input_gain_bits
            .store(gain.to_bits(), Ordering::Relaxed);
    }

    pub fn set_mic_muted(&self, muted: bool) {
        self.shared.mic_muted.store(muted, Ordering::Relaxed);
        if muted {
            self.shared
                .mic_rms_bits
                .store(0.0f32.to_bits(), Ordering::Relaxed);
        }
    }

    pub fn mic_rms(&self) -> f64 {
        f64::from(f32::from_bits(
            self.shared.mic_rms_bits.load(Ordering::Relaxed),
        ))
    }

    pub fn set_input_device(&self, device: Option<String>) {
        let _ = self.control.send(Control::SetInputDevice(device));
    }

    pub fn set_output_device(&self, device: Option<String>) {
        let _ = self.control.send(Control::SetOutputDevice(device));
    }

    /// Configures playback gain and mute state for a remote audio track.
    pub fn set_track_gain(&self, sid: &TrackSid, gain: f64, enabled: bool) {
        if let Ok(mut tracks) = self.shared.tracks.lock() {
            let entry = tracks.entry(sid.clone()).or_default();
            entry.gain = gain as f32;
            entry.enabled = enabled;
            if !enabled {
                entry.queue.clear();
                entry.primed = false;
            }
        }
    }

    /// Enqueues decoded 48 kHz interleaved stereo S16LE PCM for a remote track.
    pub fn push_remote_pcm(&self, sid: &TrackSid, pcm_i16: &[i16]) {
        if let Ok(mut tracks) = self.shared.tracks.lock() {
            let entry = tracks.entry(sid.clone()).or_default();
            if !entry.enabled {
                return;
            }
            for &s in pcm_i16 {
                entry.queue.push_back(f32::from(s) / 32768.0);
            }
            if entry.queue.len() > MAX_TRACK_BUFFER_SAMPLES {
                let excess = entry.queue.len() - MAX_TRACK_BUFFER_SAMPLES;
                entry.queue.drain(..excess);
            }
            if !entry.primed && entry.queue.len() >= JITTER_PREFILL_SAMPLES {
                entry.primed = true;
            }
        }
    }

    pub fn remove_remote_track(&self, sid: &TrackSid) {
        if let Ok(mut tracks) = self.shared.tracks.lock() {
            tracks.remove(sid);
        }
    }
}

impl Drop for AudioEngine {
    fn drop(&mut self) {
        let _ = self.control.send(Control::Stop);
    }
}

struct ActiveStream {
    _listener: pw::stream::StreamListener<()>,
    _stream: pw::stream::StreamRc,
}

/// Maps human-readable device labels (`node.description` / `node.nick`) to PipeWire `node.name`.
#[derive(Default)]
struct DeviceLookup {
    inputs: HashMap<String, String>,
    outputs: HashMap<String, String>,
}

impl DeviceLookup {
    fn resolve_input(&self, label: Option<&str>) -> Option<String> {
        let label = label?;
        self.inputs
            .get(label)
            .cloned()
            .or_else(|| Some(label.to_owned()))
    }

    fn resolve_output(&self, label: Option<&str>) -> Option<String> {
        let label = label?;
        self.outputs
            .get(label)
            .cloned()
            .or_else(|| Some(label.to_owned()))
    }
}

fn run_audio_thread(
    capture_mic: bool,
    input_device: Option<String>,
    output_device: Option<String>,
    shared: Arc<SharedAudioState>,
    mic_tx: mpsc::Sender<Vec<i16>>,
    control_rx: pw::channel::Receiver<Control>,
    ready_tx: std::sync::mpsc::Sender<Result<(), String>>,
) {
    pw::init();
    let mainloop = match pw::main_loop::MainLoopRc::new(None) {
        Ok(m) => m,
        Err(e) => {
            let _ = ready_tx.send(Err(e.to_string()));
            return;
        }
    };
    let context = match pw::context::ContextRc::new(&mainloop, None) {
        Ok(c) => c,
        Err(e) => {
            let _ = ready_tx.send(Err(e.to_string()));
            return;
        }
    };
    let core = match context.connect_rc(None) {
        Ok(c) => c,
        Err(e) => {
            let _ = ready_tx.send(Err(e.to_string()));
            return;
        }
    };
    let registry = match core.get_registry_rc() {
        Ok(r) => r,
        Err(e) => {
            let _ = ready_tx.send(Err(e.to_string()));
            return;
        }
    };

    let lookup = Rc::new(RefCell::new(DeviceLookup::default()));
    let _reg_listener = registry
        .add_listener_local()
        .global({
            let lookup = lookup.clone();
            move |global| {
                if global.type_ != ObjectType::Node {
                    return;
                }
                let Some(props) = global.props else {
                    return;
                };
                let class = props.get("media.class").unwrap_or_default();
                let Some(name) = props.get("node.name") else {
                    return;
                };
                let label = props
                    .get("node.description")
                    .or_else(|| props.get("node.nick"))
                    .unwrap_or(name);
                let mut map = lookup.borrow_mut();
                match class {
                    "Audio/Source" | "Audio/Source/Virtual" => {
                        map.inputs.insert(label.to_owned(), name.to_owned());
                    }
                    "Audio/Sink" | "Audio/Sink/Virtual" => {
                        map.outputs.insert(label.to_owned(), name.to_owned());
                    }
                    _ => {}
                }
            }
        })
        .register();

    let mic_stream: Rc<RefCell<Option<ActiveStream>>> = Rc::new(RefCell::new(if capture_mic {
        open_mic_stream(
            &core,
            lookup.borrow().resolve_input(input_device.as_deref()),
            shared.clone(),
            mic_tx.clone(),
        )
        .inspect_err(|e| eprintln!("voice: mic capture failed: {e}"))
        .ok()
    } else {
        None
    }));

    let playout_stream: Rc<RefCell<Option<ActiveStream>>> = Rc::new(RefCell::new(
        open_playout_stream(
            &core,
            lookup.borrow().resolve_output(output_device.as_deref()),
            shared.clone(),
        )
        .inspect_err(|e| eprintln!("voice: audio playout failed: {e}"))
        .ok(),
    ));

    let _ = ready_tx.send(Ok(()));

    let _control = control_rx.attach(mainloop.loop_(), {
        let mainloop = mainloop.clone();
        let core = core.clone();
        let lookup = lookup.clone();
        let shared = shared.clone();
        let mic_tx = mic_tx.clone();
        let mic_stream = mic_stream.clone();
        let playout_stream = playout_stream.clone();
        move |msg| match msg {
            Control::SetInputDevice(dev) if capture_mic => {
                let target = lookup.borrow().resolve_input(dev.as_deref());
                *mic_stream.borrow_mut() = None;
                *mic_stream.borrow_mut() =
                    open_mic_stream(&core, target, shared.clone(), mic_tx.clone())
                        .inspect_err(|e| eprintln!("voice: switch input failed: {e}"))
                        .ok();
            }
            Control::SetInputDevice(_) => {}
            Control::SetOutputDevice(dev) => {
                let target = lookup.borrow().resolve_output(dev.as_deref());
                *playout_stream.borrow_mut() = None;
                *playout_stream.borrow_mut() = open_playout_stream(&core, target, shared.clone())
                    .inspect_err(|e| eprintln!("voice: switch output failed: {e}"))
                    .ok();
            }
            Control::Stop => mainloop.quit(),
        }
    });

    mainloop.run();
}

fn open_mic_stream(
    core: &pw::core::CoreRc,
    target_object: Option<String>,
    shared: Arc<SharedAudioState>,
    mic_tx: mpsc::Sender<Vec<i16>>,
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

    let mut hop_buf: Vec<f32> = Vec::with_capacity(DENOISE_HOP * 2);
    let mut frame_i16: Vec<i16> = Vec::with_capacity(FRAME_SAMPLES);

    let listener = stream
        .add_local_listener::<()>()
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
            let muted = shared.mic_muted.load(Ordering::Relaxed);

            let (chunks, _) = bytes.as_chunks::<4>();
            for &sample_bytes in chunks {
                let s = f32::from_le_bytes(sample_bytes);
                // Scale to [-32768, 32768] which DPDFNet expects.
                hop_buf.push((s * gain).clamp(-1.0, 1.0) * 32768.0);
            }

            while hop_buf.len() >= DENOISE_HOP {
                let mut hop: Vec<f32> = hop_buf.drain(..DENOISE_HOP).collect();
                if muted {
                    shared
                        .mic_rms_bits
                        .store(0.0f32.to_bits(), Ordering::Relaxed);
                    frame_i16.clear();
                    continue;
                }

                denoise::process_mic_frame(&mut hop, SAMPLE_RATE);

                // Measure local speaking RMS (normalized to [0, 1]).
                let sum_sq: f32 = hop.iter().map(|&s| (s / 32768.0).powi(2)).sum();
                let rms = (sum_sq / DENOISE_HOP as f32).sqrt();
                shared.mic_rms_bits.store(rms.to_bits(), Ordering::Relaxed);

                for &s in &hop {
                    frame_i16.push(s.clamp(-32768.0, 32767.0) as i16);
                }

                if frame_i16.len() >= FRAME_SAMPLES {
                    let pkt: Vec<i16> = frame_i16.drain(..FRAME_SAMPLES).collect();
                    let _ = mic_tx.try_send(pkt);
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

fn open_playout_stream(
    core: &pw::core::CoreRc,
    target_object: Option<String>,
    shared: Arc<SharedAudioState>,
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

            // Mix all active remote tracks into temporary stack/heap buffer.
            let mut mix = vec![0.0f32; n_samples];
            if let Ok(mut tracks) = shared.tracks.lock() {
                for track in tracks.values_mut() {
                    if !track.enabled || !track.primed || track.gain <= 0.0 {
                        continue;
                    }
                    let available = track.queue.len().min(n_samples);
                    if available == 0 {
                        track.primed = false;
                        continue;
                    }
                    let gain = track.gain;
                    for slot in mix.iter_mut().take(available) {
                        if let Some(sample) = track.queue.pop_front() {
                            *slot += sample * gain;
                        }
                    }
                }
            }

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
