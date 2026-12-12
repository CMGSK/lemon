//! Decodes the watched share into NV12/DMA-BUF frames for the UI with
//! demand-driven pacing, and emits 1 Hz stats from `str0m` + GStreamer.

use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use futures::channel::mpsc::UnboundedSender;
use str0m::format::Codec;
use str0m::media::{MediaData, Mid};
use str0m::stats::{MediaIngressStats, PeerStats};
use tokio::sync::watch;
use tokio::task::JoinHandle;

use super::connection::VoiceEvent;
use super::nv12_frame::Nv12Frame;
use super::rtc::peer::MediaLease;
use super::rtc::room::LiveKitRoom;
use super::stats::{self, LocalCounters, Snapshot};
use super::types::{ParticipantIdentity, TrackSid};
use super::video::{self, VideoDecoder};
use crate::runtime::RUNTIME;

/// The latest decoded frame of the watched stream.
#[derive(Clone)]
pub struct Frame {
    pub streamer: ParticipantIdentity,
    pub planes: Arc<Nv12Frame>,
    gate: Arc<Gate>,
}

impl Frame {
    pub fn active(&self) -> bool {
        !self.gate.state.lock().unwrap().stopped
    }
    pub fn source_id(&self) -> u64 {
        self.gate.id
    }

    /// Call once the frame is on screen: it counts as shown, and the next
    /// one is handed over.
    pub fn request_next(&self) {
        self.gate.request_next();
    }

    /// Reports display pacing diagnostics (unexpected freeze stall and current
    /// adaptive jitter cushion) for Stats for Nerds.
    pub fn record_pacing(&self, freeze: Option<Duration>, jitter_buffer: Duration, uploaded: u64) {
        let c = &self.gate.counters;
        c.presented_at.store(c.now(), Ordering::Relaxed);
        if uploaded == 0 {
            c.imports.fetch_add(1, Ordering::Relaxed);
        } else {
            c.uploads.fetch_add(uploaded, Ordering::Relaxed);
        }
        self.gate.record_pacing(freeze, jitter_buffer);
    }
}

/// Demand-paced handoff directly from the decoder callback to the presenter's
/// `watch` channel, with zero intermediate Tokio task hops.
struct Gate {
    id: u64,
    streamer: ParticipantIdentity,
    frames: watch::Sender<Option<Frame>>,
    counters: Arc<Counters>,
    state: Mutex<GateState>,
}

struct GateState {
    ready: bool,
    pending: Option<Arc<Nv12Frame>>,
    stopped: bool,
}

impl Gate {
    fn new(
        streamer: ParticipantIdentity,
        frames: watch::Sender<Option<Frame>>,
        counters: Arc<Counters>,
    ) -> Arc<Self> {
        static NEXT_SOURCE: AtomicU64 = AtomicU64::new(0);
        Arc::new(Self {
            id: NEXT_SOURCE.fetch_add(1, Ordering::Relaxed),
            streamer,
            frames,
            counters,
            state: Mutex::new(GateState {
                // Permit the first frame immediately before the view calls `request_next()`.
                ready: true,
                pending: None,
                stopped: false,
            }),
        })
    }

    fn deliver(self: &Arc<Self>, planes: Arc<Nv12Frame>) {
        let publish = {
            let mut state = self.state.lock().unwrap();
            if state.stopped {
                return;
            }
            if state.ready {
                state.ready = false;
                Some(planes)
            } else {
                // Drop any superseded unshown frame right away so its VA-API
                // surface returns to the decoder pool immediately.
                if state.pending.replace(planes).is_some() {
                    self.counters.frames_dropped.fetch_add(1, Ordering::Relaxed);
                }
                None
            }
        };
        if let Some(planes) = publish {
            self.publish(planes);
        }
    }

    fn request_next(self: &Arc<Self>) {
        self.counters.shown.fetch_add(1, Ordering::Relaxed);
        let next = {
            let mut state = self.state.lock().unwrap();
            if state.stopped {
                return;
            }
            match state.pending.take() {
                Some(planes) => Some(planes),
                None => {
                    state.ready = true;
                    None
                }
            }
        };
        if let Some(planes) = next {
            self.publish(planes);
        }
    }

    fn publish(self: &Arc<Self>, planes: Arc<Nv12Frame>) {
        self.frames.send_if_modified(|slot| {
            if self.state.lock().unwrap().stopped {
                return false;
            }
            *slot = Some(Frame {
                streamer: self.streamer.clone(),
                planes,
                gate: self.clone(),
            });
            true
        });
    }

    fn record_pacing(&self, freeze: Option<Duration>, jitter_buffer: Duration) {
        self.counters
            .jitter_buffer_nanos
            .store(jitter_buffer.as_nanos() as u64, Ordering::Relaxed);
        if let Some(duration) = freeze {
            self.counters.freezes.fetch_add(1, Ordering::Relaxed);
            self.counters
                .freeze_nanos
                .fetch_add(duration.as_nanos() as u64, Ordering::Relaxed);
        }
    }

    fn stop(&self) {
        let mut state = self.state.lock().unwrap();
        state.stopped = true;
        state.pending = None;
    }
}

/// A watched frame's streamer and size, which change far less often than
/// the frames.
pub(super) type FrameSize = Option<(ParticipantIdentity, (u32, u32))>;

/// Follows `frames` off the UI thread, so the UI wakes only when the frame
/// size changes or the stream comes or goes.
pub(super) fn sizes(mut frames: watch::Receiver<Option<Frame>>) -> watch::Receiver<FrameSize> {
    let (sender, sizes) = watch::channel(None);
    RUNTIME.spawn(async move {
        loop {
            tokio::select! {
                changed = frames.changed() => if changed.is_err() {
                    return;
                },
                () = sender.closed() => return,
            }
            let frame = frames.borrow_and_update();
            sender.send_if_modified(|current| {
                let same = match (&*current, frame.as_ref()) {
                    (Some((streamer, size)), Some(frame)) => {
                        *streamer == frame.streamer && *size == frame.planes.size()
                    }
                    (None, None) => true,
                    _ => false,
                };
                if same {
                    return false;
                }
                *current = frame
                    .as_ref()
                    .map(|frame| (frame.streamer.clone(), frame.planes.size()));
                true
            });
        }
    });
    sizes
}

const NO_JITTER_BUFFER: u64 = u64::MAX;

struct Counters {
    origin: Instant,
    received_at: AtomicU64,
    submitted_at: AtomicU64,
    decoded_at: AtomicU64,
    presented_at: AtomicU64,
    imports: AtomicU64,
    uploads: AtomicU64,
    frames: AtomicU64,
    received_frames: AtomicU64,
    decode_nanos: AtomicU64,
    convert_nanos: AtomicU64,
    shown: AtomicU64,
    frames_dropped: AtomicU32,
    freezes: AtomicU32,
    freeze_nanos: AtomicU64,
    jitter_buffer_nanos: AtomicU64,
    key_frames: AtomicU32,
}

impl Default for Counters {
    fn default() -> Self {
        Self {
            origin: Instant::now(),
            received_at: Default::default(),
            submitted_at: Default::default(),
            decoded_at: Default::default(),
            presented_at: Default::default(),
            imports: Default::default(),
            uploads: Default::default(),
            frames: AtomicU64::new(0),
            received_frames: AtomicU64::new(0),
            decode_nanos: AtomicU64::new(0),
            convert_nanos: AtomicU64::new(0),
            shown: AtomicU64::new(0),
            frames_dropped: AtomicU32::new(0),
            freezes: AtomicU32::new(0),
            freeze_nanos: AtomicU64::new(0),
            jitter_buffer_nanos: AtomicU64::new(NO_JITTER_BUFFER),
            key_frames: AtomicU32::new(0),
        }
    }
}

impl Counters {
    fn now(&self) -> u64 {
        self.origin.elapsed().as_millis() as u64 + 1
    }
    fn age(&self, t: &AtomicU64) -> Option<u64> {
        let stamp = t.load(Ordering::Relaxed);
        (stamp != 0).then(|| self.now().saturating_sub(stamp))
    }
    fn load(&self) -> LocalCounters {
        let jitter_ns = self.jitter_buffer_nanos.load(Ordering::Relaxed);
        LocalCounters {
            imports: self.imports.load(Ordering::Relaxed),
            uploads: self.uploads.load(Ordering::Relaxed),
            ages: [
                &self.received_at,
                &self.submitted_at,
                &self.decoded_at,
                &self.presented_at,
            ]
            .map(|stamp| self.age(stamp)),
            frames: self.frames.load(Ordering::Relaxed),
            decode_time: Duration::from_nanos(self.decode_nanos.load(Ordering::Relaxed)),
            convert_time: Duration::from_nanos(self.convert_nanos.load(Ordering::Relaxed)),
            shown: self.shown.load(Ordering::Relaxed),
            frames_dropped: self.frames_dropped.load(Ordering::Relaxed),
            freezes: self.freezes.load(Ordering::Relaxed),
            freeze_duration: Duration::from_nanos(self.freeze_nanos.load(Ordering::Relaxed)),
            jitter_buffer_ms: (jitter_ns != NO_JITTER_BUFFER).then(|| jitter_ns as f64 / 1e6),
            key_frames: self.key_frames.load(Ordering::Relaxed),
        }
    }
}

/// How often to ask for a keyframe while the stream has not decoded yet.
const KEYFRAME_RETRY: Duration = Duration::from_secs(1);
/// Minimum interval between PLIs triggered by packet gaps, so brief loss never
/// floods the sender with back-to-back keyframe stalls.
const PLI_COOLDOWN: Duration = Duration::from_millis(500);

/// Running video decoder + stats emitter for one watched stream.
pub(super) struct VideoForwarder {
    packet_tx: std::sync::mpsc::SyncSender<(Box<MediaData>, MediaLease)>,
    dropped: AtomicBool,
    snapshot: Arc<Mutex<Snapshot>>,
    stop: Arc<AtomicBool>,
    gate: Arc<Gate>,
    stats_task: JoinHandle<()>,
}

// Silence, a hidden view or an idle publisher is not a decoder failure.
// Only count a continuous run of submitted frames without a single output.
#[derive(Default)]
struct DecodeProgress {
    last: Option<Instant>,
    waiting: Option<Instant>,
    frames: u64,
}
impl DecodeProgress {
    fn stalled(&mut self, now: Instant, frames: u64) -> bool {
        if self.frames != frames
            || self
                .last
                .is_none_or(|last| now.duration_since(last) > Duration::from_secs(1))
        {
            self.frames = frames;
            self.waiting = Some(now);
        }
        self.last = Some(now);
        self.waiting
            .is_some_and(|start| now.duration_since(start) >= Duration::from_secs(2))
    }
}
#[test]
fn decoder_stall_requires_continuing_input_without_new_output() {
    let mut progress = DecodeProgress::default();
    let t = Instant::now();
    for (s, n, stalled) in [
        (0, 0, false),
        (1, 3, false),
        (10, 3, false),
        (11, 3, false),
        (12, 3, true),
        (13, 4, false),
    ] {
        assert_eq!(progress.stalled(t + Duration::from_secs(s), n), stalled);
    }
}

impl VideoForwarder {
    pub fn spawn(
        room: LiveKitRoom,
        mid: Mid,
        track_sid: TrackSid,
        streamer: ParticipantIdentity,
        frames: watch::Sender<Option<Frame>>,
        events: UnboundedSender<VoiceEvent>,
    ) -> std::io::Result<Self> {
        // str0m may release a full reordering burst after a resubscribe. Hold
        // 300 ms at 120 fps plus startup headroom while the decoder opens.
        // The shared byte budget and 150 ms queue-age limit still apply.
        let (packet_tx, packet_rx) =
            std::sync::mpsc::sync_channel::<(Box<MediaData>, MediaLease)>(48);
        let counters = Arc::new(Counters::default());
        let snapshot = Arc::new(Mutex::new(Snapshot::default()));
        let stop = Arc::new(AtomicBool::new(false));
        let gate = Gate::new(streamer.clone(), frames, counters.clone());

        // Dedicated OS thread for GStreamer VA-API/SW video decoding so opening
        // pipelines and feeding buffers never touch the Tokio runtime. Decoded
        // frames flow straight from GStreamer's `new_sample` callback into `gate`.
        let dec_stop = stop.clone();
        let dec_counters = counters.clone();
        let dec_snapshot = snapshot.clone();
        let dec_room = room.clone();
        let dec_gate = gate.clone();
        std::thread::Builder::new()
            .name("lemon-video-decode".into())
            .spawn(move || {
                let mut decoder: Option<(Codec, VideoDecoder)> = None;
                let decoded_any = Arc::new(AtomicBool::new(false));
                let mut last_keyframe_request = Instant::now() - PLI_COOLDOWN;
                let mut recovering = false;
                let mut software = None;
                let mut progress = DecodeProgress::default();
                let mut stalled = false;
                let mut retry_at = Instant::now();
                while !dec_stop.load(Ordering::Relaxed) {
                    if let Some((codec, dec)) = &decoder
                        && (dec.failed() || stalled)
                    {
                        if dec.hardware() {
                            software = Some(*codec);
                        } else {
                            retry_at = Instant::now() + Duration::from_secs(1);
                        }
                        drop(decoder.take());
                        recovering = true;
                    }
                    let (md, lease) = match packet_rx.recv_timeout(Duration::from_millis(250)) {
                        Ok(packet) => packet,
                        Err(std::sync::mpsc::RecvTimeoutError::Disconnected) => break,
                        Err(_) => {
                            if (recovering || !decoded_any.load(Ordering::Acquire))
                                && last_keyframe_request.elapsed() >= KEYFRAME_RETRY
                            {
                                dec_room.request_keyframe(mid);
                                last_keyframe_request = Instant::now();
                            }
                            continue;
                        }
                    };
                    // Until a frame decodes, keep asking: one request may reach the
                    // sender before the SFU forwards it, and screen shares send keyframes rarely.
                    let since_pli = last_keyframe_request.elapsed();
                    let expired = lease.received.elapsed() > Duration::from_millis(150);
                    recovering |= expired || !md.contiguous;
                    let gap = recovering && since_pli >= PLI_COOLDOWN;
                    let waiting =
                        !decoded_any.load(Ordering::Relaxed) && since_pli >= KEYFRAME_RETRY;
                    if gap || waiting {
                        dec_room.request_keyframe(mid);
                        last_keyframe_request = Instant::now();
                    }
                    dec_counters.received_frames.fetch_add(1, Ordering::Relaxed);
                    let codec = md.params.spec().codec;
                    if Instant::now() < retry_at
                        || expired
                        || (recovering && !video::is_keyframe(codec, &md.data))
                    {
                        dec_counters.frames_dropped.fetch_add(1, Ordering::Relaxed);
                        continue;
                    }
                    recovering = false;
                    let needs_new = decoder.as_ref().is_none_or(|(c, _)| *c != codec);
                    if needs_new {
                        // Drop the previous pipeline before opening a replacement.
                        drop(decoder.take());
                        progress = DecodeProgress::default();
                        stalled = false;
                        decoded_any.store(false, Ordering::Release);
                        let cb_counters = dec_counters.clone();
                        let cb_snapshot = dec_snapshot.clone();
                        let cb_gate = dec_gate.clone();
                        let cb_decoded_any = decoded_any.clone();
                        let last_size = Mutex::new(None);
                        decoder = match VideoDecoder::open(
                            codec,
                            software == Some(codec),
                            move |decoded| {
                                cb_decoded_any.store(true, Ordering::Relaxed);
                                cb_counters
                                    .decoded_at
                                    .store(cb_counters.now(), Ordering::Relaxed);
                                let decode_ns = decoded.decode_time.as_nanos() as u64;
                                let size = (decoded.width, decoded.height);
                                let dmabuf = decoded.dmabuf.is_some();
                                let wrap_started = Instant::now();
                                let frame = Arc::new(Nv12Frame::from_decoded(decoded));
                                let wrap_ns = wrap_started.elapsed().as_nanos() as u64;
                                cb_counters.frames.fetch_add(1, Ordering::Relaxed);
                                cb_counters
                                    .decode_nanos
                                    .fetch_add(decode_ns, Ordering::Relaxed);
                                cb_counters
                                    .convert_nanos
                                    .fetch_add(wrap_ns, Ordering::Relaxed);
                                if let Ok(mut cached) = last_size.lock()
                                    && *cached != Some((size, dmabuf))
                                {
                                    *cached = Some((size, dmabuf));
                                    if let Ok(mut snap) = cb_snapshot.lock() {
                                        snap.resolution = Some(size);
                                        snap.dmabuf = Some(dmabuf);
                                    }
                                }
                                cb_gate.deliver(frame);
                            },
                        ) {
                            Ok(dec) => {
                                if let Ok(mut snap) = dec_snapshot.lock() {
                                    snap.video_codec = Some(stats::codec_label(
                                        &codec.to_string(),
                                        &md.params.spec().format.to_string(),
                                    ));
                                    snap.decoder = Some(dec.implementation().to_owned());
                                    snap.hardware = Some(dec.hardware());
                                }
                                Some((codec, dec))
                            }
                            Err(e) => {
                                retry_at = Instant::now() + Duration::from_secs(1);
                                recovering = true;
                                eprintln!("voice: failed to open video decoder for {codec:?}: {e}");
                                None
                            }
                        };
                    }
                    let Some((_, dec)) = decoder.as_mut() else {
                        continue;
                    };
                    if video::is_keyframe(codec, &md.data) {
                        dec_counters.key_frames.fetch_add(1, Ordering::Relaxed);
                    }
                    let pts_ns = ((u128::from(md.time.numer()) * 1_000_000_000) / 90_000) as u64;
                    dec_counters
                        .submitted_at
                        .store(dec_counters.now(), Ordering::Relaxed);
                    stalled = progress
                        .stalled(Instant::now(), dec_counters.frames.load(Ordering::Relaxed));
                    if let Err(e) = dec.push_received(md.data, pts_ns, lease.received) {
                        if dec.hardware() {
                            software = Some(codec);
                        }
                        drop(decoder.take());
                        recovering = true;
                        eprintln!("voice: video decode error: {e}");
                        dec_room.request_keyframe(mid);
                        last_keyframe_request = Instant::now();
                    }
                }
            })?;

        // 1 Hz stats emitter.
        let stats_stop = stop.clone();
        let stats_snap = snapshot.clone();
        let stats_counters = counters.clone();
        let stats_task = RUNTIME.spawn(async move {
            let mut ticks = tokio::time::interval(Duration::from_secs(1));
            ticks.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
            let mut previous: Option<(Instant, Snapshot)> = None;
            loop {
                ticks.tick().await;
                if stats_stop.load(Ordering::Relaxed) {
                    break;
                }
                let now = Instant::now();
                let mut current = stats_snap.lock().unwrap().clone();
                current.local = stats_counters.load();
                current.video_frames_received =
                    stats_counters.received_frames.load(Ordering::Relaxed);
                let (elapsed, before) = match &previous {
                    Some((at, before)) => ((now - *at).as_secs_f64(), Some(before)),
                    None => (0.0, None),
                };
                let derived = stats::derive(track_sid.clone(), before, &current, elapsed);
                if events
                    .unbounded_send(VoiceEvent::Stats(streamer.clone(), Box::new(derived)))
                    .is_err()
                {
                    break;
                }
                previous = Some((now, current));
            }
        });

        Ok(Self {
            packet_tx,
            dropped: AtomicBool::new(false),
            snapshot,
            stop,
            gate,
            stats_task,
        })
    }

    pub fn push_media(&self, mut data: Box<MediaData>, lease: MediaLease) {
        self.gate
            .counters
            .received_at
            .store(self.gate.counters.now(), Ordering::Relaxed);
        data.contiguous &= !self.dropped.swap(false, Ordering::Relaxed);
        if self.packet_tx.try_send((data, lease)).is_err() {
            self.dropped.store(true, Ordering::Relaxed);
            self.gate
                .counters
                .frames_dropped
                .fetch_add(1, Ordering::Relaxed);
        }
    }

    pub fn update_video_ingress(&self, stats: &MediaIngressStats) {
        if let Ok(mut snap) = self.snapshot.lock() {
            snap.apply_video_ingress(stats);
        }
    }

    pub fn update_audio_ingress(&self, stats: &MediaIngressStats) {
        if let Ok(mut snap) = self.snapshot.lock() {
            snap.apply_audio_ingress(stats);
        }
    }

    pub fn update_peer_stats(&self, stats: &PeerStats, relayed: bool) {
        if let Ok(mut snap) = self.snapshot.lock() {
            snap.apply_peer_stats(stats, relayed);
        }
    }
}

impl Drop for VideoForwarder {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
        self.gate.stop();
        self.stats_task.abort();
    }
}

#[test]
fn late_decoder_callback_cannot_replace_a_new_stream() {
    let (tx, rx) = watch::channel(None);
    let make_gate = || Gate::new(ParticipantIdentity::from("a"), tx.clone(), Arc::default());
    let old = make_gate();
    let current = make_gate();
    let frame = Arc::new(Nv12Frame::from_cpu_nv12(2, 2, vec![0; 4], 2, vec![0; 2], 2));
    old.stop();
    current.deliver(frame.clone());
    old.publish(frame);
    assert_eq!(rx.borrow().as_ref().unwrap().gate.id, current.id);
    tx.send_replace(None);
}
