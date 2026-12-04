//! Decodes the watched share into frames for the UI, and polls its stats.

use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant};

use futures::StreamExt as _;
use futures::channel::mpsc::UnboundedSender;
use gpui_kit::RenderImage;
use livekit::prelude::*;
use livekit::webrtc::native::yuv_helper;
use livekit::webrtc::prelude::{I420Buffer, VideoBuffer, VideoBufferType};
use livekit::webrtc::video_frame::native::VideoFrameBufferExt as _;
use livekit::webrtc::video_stream::native::NativeVideoStream;
use tokio::sync::watch;
use tokio::task::JoinHandle;

use super::connection::VoiceEvent;
use super::screenshare::screenshare_audio;
use super::stats::{self, LocalCounters, Snapshot};
use crate::runtime::RUNTIME;

/// The latest decoded frame of the watched stream.
#[derive(Clone)]
pub struct Frame {
    pub streamer: ParticipantIdentity,
    pub image: Arc<RenderImage>,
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
        let counters = Counters::default();
        let identity = streamer.identity();
        tokio::join!(
            forward_frames(&track, &identity, &frames, &counters),
            poll_stats(&track, &track_sid, &streamer, &counters, &events),
        );
    })
}

/// Our side of the stats: frames out of the decoder and the time spent
/// converting them.
#[derive(Default)]
struct Counters {
    frames: AtomicU64,
    convert_nanos: AtomicU64,
}

impl Counters {
    fn load(&self) -> LocalCounters {
        LocalCounters {
            frames: self.frames.load(Ordering::Relaxed),
            convert_time: Duration::from_nanos(self.convert_nanos.load(Ordering::Relaxed)),
        }
    }
}

async fn forward_frames(
    track: &RemoteVideoTrack,
    streamer: &ParticipantIdentity,
    frames: &watch::Sender<Option<Frame>>,
    counters: &Counters,
) {
    // Holds one frame and drops older ones when the UI falls behind.
    let mut stream = NativeVideoStream::new(track.rtc_track());
    while let Some(frame) = stream.next().await {
        let started = Instant::now();
        let image = render_image(&*frame.buffer);
        let nanos = started.elapsed().as_nanos().try_into().unwrap_or(u64::MAX);
        counters.frames.fetch_add(1, Ordering::Relaxed);
        counters.convert_nanos.fetch_add(nanos, Ordering::Relaxed);
        let Some(image) = image else {
            continue;
        };
        frames.send_replace(Some(Frame {
            streamer: streamer.clone(),
            image,
        }));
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

fn render_image(buffer: &dyn VideoBuffer) -> Option<Arc<RenderImage>> {
    let converted;
    let i420 = match buffer.buffer_type() {
        VideoBufferType::I420 => buffer.as_i420()?,
        other => {
            converted = match other {
                VideoBufferType::Native => buffer.as_native()?.to_i420(),
                VideoBufferType::I420A => buffer.as_i420a()?.to_i420(),
                VideoBufferType::I422 => buffer.as_i422()?.to_i420(),
                VideoBufferType::I444 => buffer.as_i444()?.to_i420(),
                VideoBufferType::I010 => buffer.as_i010()?.to_i420(),
                VideoBufferType::NV12 => buffer.as_nv12()?.to_i420(),
                _ => return None,
            };
            &converted
        }
    };
    let (width, height) = (i420.width(), i420.height());
    let pixels = image::RgbaImage::from_raw(width, height, i420_to_bgra(i420))?;
    Some(Arc::new(RenderImage::new([image::Frame::new(pixels)])))
}

/// GPUI stores render images as BGRA, which libyuv calls ARGB.
fn i420_to_bgra(buffer: &I420Buffer) -> Vec<u8> {
    let (width, height) = (buffer.width(), buffer.height());
    let (stride_y, stride_u, stride_v) = buffer.strides();
    let (y, u, v) = buffer.data();
    let mut bgra = vec![0; width as usize * height as usize * 4];
    yuv_helper::i420_to_argb(
        y,
        stride_y,
        u,
        stride_u,
        v,
        stride_v,
        &mut bgra,
        width * 4,
        width as i32,
        height as i32,
    );
    bgra
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn red_converts_to_bgra_red() {
        let mut buffer = I420Buffer::new(4, 2);
        let (y, u, v) = buffer.data_mut();
        y.fill(81);
        u.fill(90);
        v.fill(240);
        let bgra = i420_to_bgra(&buffer);
        assert_eq!(bgra.len(), 4 * 2 * 4);
        let (pixels, rest) = bgra.as_chunks::<4>();
        assert!(rest.is_empty());
        for pixel in pixels {
            assert_eq!(*pixel, [0, 0, 254, 255]);
        }
    }
}
