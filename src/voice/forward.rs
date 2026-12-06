//! Decodes the watched share into frames for the UI, and polls its stats.

use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant};

use futures::StreamExt as _;
use futures::channel::mpsc::UnboundedSender;
use livekit::prelude::*;
use livekit::webrtc::video_stream::native::NativeVideoStream;
use tokio::sync::{Notify, watch};
use tokio::task::JoinHandle;

use super::connection::VoiceEvent;
use super::nv12_frame::Nv12Frame;
use super::screenshare::screenshare_audio;
use super::stats::{self, LocalCounters, Snapshot};
use crate::runtime::RUNTIME;

/// The latest decoded frame of the watched stream.
#[derive(Clone)]
pub struct Frame {
    pub streamer: ParticipantIdentity,
    pub planes: Arc<Nv12Frame>,
    demand: Arc<Notify>,
    counters: Arc<Counters>,
}

impl Frame {
    /// Call once the frame is on screen: it counts as shown, and the next
    /// one is converted.
    pub fn request_next(&self) {
        self.counters.shown.fetch_add(1, Ordering::Relaxed);
        self.demand.notify_one();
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
            let size = frames
                .borrow_and_update()
                .as_ref()
                .map(|frame| (frame.streamer.clone(), frame.planes.size()));
            sender.send_if_modified(|current| {
                let changed = *current != size;
                *current = size;
                changed
            });
        }
    });
    sizes
}

/// Runs until aborted.
pub(super) fn spawn(
    track: RemoteVideoTrack,
    track_sid: TrackSid,
    streamer: RemoteParticipant,
    frames: watch::Sender<Option<Frame>>,
    events: UnboundedSender<VoiceEvent>,
) -> JoinHandle<()> {
    RUNTIME.spawn(async move {
        let counters = Arc::new(Counters::default());
        let identity = streamer.identity();
        tokio::join!(
            forward_frames(&track, &identity, &frames, &counters),
            poll_stats(&track, &track_sid, &streamer, &counters, &events),
        );
    })
}

/// Our side of the stats: frames out of the decoder, the time spent
/// converting them, and the frames the view showed.
#[derive(Default)]
struct Counters {
    frames: AtomicU64,
    convert_nanos: AtomicU64,
    shown: AtomicU64,
}

impl Counters {
    fn load(&self) -> LocalCounters {
        LocalCounters {
            frames: self.frames.load(Ordering::Relaxed),
            convert_time: Duration::from_nanos(self.convert_nanos.load(Ordering::Relaxed)),
            shown: self.shown.load(Ordering::Relaxed),
        }
    }
}

async fn forward_frames(
    track: &RemoteVideoTrack,
    streamer: &ParticipantIdentity,
    frames: &watch::Sender<Option<Frame>>,
    counters: &Arc<Counters>,
) {
    // Holds one frame and drops older ones when the UI falls behind.
    let mut stream = NativeVideoStream::new(track.rtc_track());
    let demand = Arc::new(Notify::new());
    while let Some(frame) = stream.next().await {
        let started = Instant::now();
        let planes = Nv12Frame::new(frame.buffer).map(Arc::new);
        let nanos = started.elapsed().as_nanos().try_into().unwrap_or(u64::MAX);
        counters.frames.fetch_add(1, Ordering::Relaxed);
        counters.convert_nanos.fetch_add(nanos, Ordering::Relaxed);
        let Some(planes) = planes else {
            continue;
        };
        frames.send_replace(Some(Frame {
            streamer: streamer.clone(),
            planes,
            demand: demand.clone(),
            counters: counters.clone(),
        }));
        // While the view is busy or hidden, WebRTC retains the latest decoded
        // frame. Convert that one when the view is ready for another image.
        demand.notified().await;
    }
}

/// Sends the watched stream's stats about once a second until aborted.
async fn poll_stats(
    track: &RemoteVideoTrack,
    track_sid: &TrackSid,
    streamer: &RemoteParticipant,
    counters: &Counters,
    events: &UnboundedSender<VoiceEvent>,
) {
    let mut ticks = tokio::time::interval(Duration::from_secs(1));
    ticks.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
    let mut previous: Option<(Instant, Snapshot)> = None;
    loop {
        ticks.tick().await;
        let video = match track.get_stats().await {
            Ok(video) => video,
            Err(error) => {
                eprintln!("voice: no stats for {track_sid}: {error}");
                continue;
            }
        };
        // Only a subscribed publication has a track.
        let audio = screenshare_audio(
            streamer
                .track_publications()
                .into_values()
                .map(|publication| (publication.sid(), publication.source(), publication)),
        )
        .and_then(|publication| publication.track());
        let audio = match audio {
            Some(RemoteTrack::Audio(audio)) => audio.get_stats().await.ok(),
            _ => None,
        };
        let now = Instant::now();
        let snapshot = Snapshot::parse(&video, audio.as_deref(), counters.load());
        let (elapsed, before) = match &previous {
            Some((at, before)) => ((now - *at).as_secs_f64(), Some(before)),
            None => (0.0, None),
        };
        let stats = stats::derive(track_sid.clone(), before, &snapshot, elapsed);
        if events
            .unbounded_send(VoiceEvent::Stats(streamer.identity(), Box::new(stats)))
            .is_err()
        {
            return;
        }
        previous = Some((now, snapshot));
    }
}
