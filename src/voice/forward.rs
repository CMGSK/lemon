//! Decodes the watched share into NV12/DMA-BUF frames for the UI with
//! demand-driven pacing, and emits 1 Hz stats from `str0m` + GStreamer.

use crate::voice::lifecycle::Worker;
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

mod decoder;
mod delivery;
mod metrics;
mod recovery;
pub use delivery::Frame;
use delivery::Gate;
pub(super) use delivery::{FrameSize, sizes};
use metrics::{Counters, Metrics};
/// Running video decoder + stats emitter for one watched stream.
pub(super) struct VideoForwarder {
    packet_tx: std::sync::mpsc::SyncSender<(Box<MediaData>, MediaLease)>,
    dropped: AtomicBool,
    pub(super) metrics: Metrics,
    stop: Arc<AtomicBool>,
    gate: Arc<Gate>,
    stats_task: JoinHandle<()>,
    _decoder: Worker,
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

        let metrics = Metrics::default();
        let stop = Arc::new(AtomicBool::new(false));
        let gate = Gate::new(streamer.clone(), frames, metrics.counters.clone());
        let thread = decoder::spawn(
            room,
            mid,
            packet_rx,
            stop.clone(),
            gate.clone(),
            metrics.clone(),
        )?;
        let stats_task = metrics.report(track_sid, streamer, events, stop.clone());
        Ok(Self {
            _decoder: Worker::new(thread),
            packet_tx,
            dropped: AtomicBool::new(false),
            metrics,
            stop,
            gate,
            stats_task,
        })
    }

    pub fn push_media(&self, mut data: Box<MediaData>, lease: MediaLease) {
        self.metrics
            .counters
            .received_at
            .store(self.metrics.counters.now(), Ordering::Relaxed);
        data.contiguous &= !self.dropped.swap(false, Ordering::Relaxed);
        if self.packet_tx.try_send((data, lease)).is_err() {
            self.dropped.store(true, Ordering::Relaxed);
            self.metrics
                .counters
                .frames_dropped
                .fetch_add(1, Ordering::Relaxed);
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
