//! Our own screen share: the captured screen and desktop audio, encoded with
//! GStreamer VA-API / Opus and published straight to `LiveKitRoom`.

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::time::{Duration, Instant};

use super::lifecycle::Transmission;
use anyhow::Result;
use futures::channel::mpsc::UnboundedSender;
use str0m::media::{Frequency, MediaTime};
use tokio::sync::{Notify, mpsc, watch};
use tokio_util::sync::{CancellationToken, DropGuard};

use super::connection::VoiceEvent;
use super::desktop_audio::DesktopAudio;
use super::opus::{FRAME_SAMPLES, OpusEncoder};
use super::rate_policy::RatePolicy;
use super::rtc::room::{LiveKitRoom, PublishedTrack};
use super::screen_capture::{CaptureEvent, LocalVideoSource, PreviewFrames, ScreenCapture};
use super::share_settings::{Resolution, ShareSettings};
use super::types::{TrackSource, VideoResolution};
use super::video::VideoEncoder;
use crate::runtime::RUNTIME;

/// Fluxer's stream audio bitrate.
const AUDIO_BITRATE: u64 = 128_000;
/// Room left for the audio tracks and packet headers when reserving BWE.
const AUDIO_HEADROOM: u64 = 1_000_000;
/// The stream audio, the mic and packet headers, kept out of the estimate
/// before video takes the rest.
const AUDIO_RESERVE: u64 = 300_000;
/// Below this a screen is unreadable, so video stops yielding to congestion.
const MIN_VIDEO_BITRATE: u64 = 250_000;
/// Extra frames sent at full rate after motion stops so CBR sharpens static text.
const SETTLE_FRAMES: u8 = 3;
/// Keepalive encode cadence while the captured screen has not changed at all.
const IDLE_INTERVAL: Duration = Duration::from_millis(500);
/// Groups the video and audio so viewers play them in sync.
const STREAM: &str = "screen_share";

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct ShareId(u64);

impl ShareId {
    pub fn next(self) -> Self {
        Self(self.0 + 1)
    }
}

/// Dropping it stops capturing at once and unpublishes the tracks.
pub struct Share {
    settings: watch::Sender<ShareSettings>,
    keyframe_tx: watch::Sender<Option<PublishedTrack>>,
    _capture: ScreenCapture,
    _stop: DropGuard,
}

impl Share {
    pub fn start(
        id: ShareId,
        settings: ShareSettings,
        room: LiveKitRoom,
        events: UnboundedSender<VoiceEvent>,
        cancel: CancellationToken,
    ) -> Self {
        let (sender, settings_rx) = watch::channel(settings);
        let (keyframe_tx, keyframe_rx) = watch::channel(None);
        let (capture, captured) = ScreenCapture::start(settings_rx.clone());
        let publisher = Publisher {
            id,
            room,
            events,
            settings: settings_rx,
            captured,
            cancel: cancel.clone(),
            preview: capture.preview_frames(),
            keyframe_rx,
            source: None,
            video: None,
            audio: None,
        };
        RUNTIME.spawn(publisher.run());
        Self {
            settings: sender,
            keyframe_tx,
            _capture: capture,
            _stop: cancel.drop_guard(),
        }
    }

    pub fn configure(&self, settings: ShareSettings) {
        self.settings.send_if_modified(|current| {
            let changed = *current != settings;
            *current = settings;
            changed
        });
    }

    pub fn request_keyframe(&self, track: PublishedTrack) {
        let _ = self.keyframe_tx.send(Some(track));
    }
}

struct Publisher {
    cancel: CancellationToken,
    id: ShareId,
    room: LiveKitRoom,
    events: UnboundedSender<VoiceEvent>,
    settings: watch::Receiver<ShareSettings>,
    captured: mpsc::UnboundedReceiver<CaptureEvent>,
    preview: PreviewFrames,
    keyframe_rx: watch::Receiver<Option<PublishedTrack>>,
    source: Option<(Resolution, LocalVideoSource)>,
    video: Option<PublishedVideo>,
    audio: Option<PublishedAudio>,
}

struct PublishedVideo {
    track: PublishedTrack,
    size: VideoResolution,
    settings: ShareSettings,
    target_bitrate: Arc<AtomicU64>,
    force_keyframe: Arc<AtomicBool>,
    stop: Arc<AtomicBool>,
    wake: Arc<Notify>,
    encode_thread: Option<std::thread::JoinHandle<()>>,
}

impl PublishedVideo {
    /// Applies a bitrate-ceiling-only change in place with zero viewer pause.
    fn retune(&mut self, room: &LiveKitRoom, settings: ShareSettings) -> bool {
        let same_stream = ShareSettings {
            limits: self.settings.limits,
            ..settings
        } == self.settings;
        if !same_stream {
            return false;
        }
        let bitrate = settings.bitrate(self.size.width, self.size.height);
        self.target_bitrate.store(bitrate, Ordering::Relaxed);
        room.set_publisher_bwe(0, bitrate + AUDIO_HEADROOM);
        self.wake.notify_one();
        self.settings = settings;
        true
    }
}

/// Video gets what the settings allow, lowered to 90% of the uplink headroom
/// beside the audio so we stay below congestion instead of oscillating against
/// the link ceiling and stalling frames behind queued packets.
fn video_bitrate(ceiling: u64, estimate: Option<u64>) -> u64 {
    match estimate {
        Some(bps) => {
            let headroom = bps.saturating_sub(AUDIO_RESERVE) * 9 / 10;
            ceiling.min(headroom.max(MIN_VIDEO_BITRATE))
        }
        None => ceiling,
    }
}

impl Drop for PublishedVideo {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
        self.wake.notify_one();
    }
}

struct PublishedAudio {
    _capture: DropGuard,
    track: PublishedTrack,
    stop: Arc<AtomicBool>,
}

impl Drop for PublishedAudio {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
    }
}

impl Publisher {
    async fn run(mut self) {
        let mut announced = false;
        let mut health = tokio::time::interval(Duration::from_secs(1));
        loop {
            let source_changed = tokio::select! {
                _ = self.cancel.cancelled() => break,
                _ = health.tick() => {
                    if self.video.as_ref().and_then(|v|v.encode_thread.as_ref()).is_some_and(|t|t.is_finished()) {break;}
                    continue;
                }
                event = self.captured.recv() => match event {
                    Some(CaptureEvent::Started(resolution, source)) => {
                        self.source = Some((resolution, source));
                        true
                    }
                    Some(CaptureEvent::Ended) | None => break,
                },
                changed = self.settings.changed() => match changed {
                    Ok(()) => false,
                    Err(_) => break,
                },
                Ok(()) = self.keyframe_rx.changed() => {
                    let Some(track) = *self.keyframe_rx.borrow_and_update() else {continue};
                    if let Some(video) = &self.video && video.track == track {
                        video.force_keyframe.store(true, Ordering::Relaxed);
                        video.wake.notify_one();
                    }
                    continue;
                }
            };
            if let Err(error) = self.configure(source_changed).await {
                eprintln!("voice: screen share failed: {error}");
                break;
            }
            if self.stopped() {
                break;
            }
            if !announced && self.video.is_some() {
                self.events
                    .unbounded_send(VoiceEvent::ShareStarted(self.id, self.preview.clone()))
                    .ok();
                announced = true;
            }
        }
        let notify = !self.stopped();
        self.cancel.cancel();
        self.unpublish().await;
        if notify {
            self.events
                .unbounded_send(VoiceEvent::ShareEnded(self.id))
                .ok();
        }
    }

    fn stopped(&self) -> bool {
        self.cancel.is_cancelled() || self.settings.has_changed().is_err()
    }

    async fn configure(&mut self, source_changed: bool) -> Result<()> {
        let settings = *self.settings.borrow_and_update();
        if !source_changed
            && let Some(video) = &mut self.video
            && (video.settings == settings || video.retune(&self.room, settings))
        {
            return Ok(());
        }
        self.unpublish_video().await?;
        if self.stopped() {
            return Ok(());
        }
        let Some((resolution, source)) = &self.source else {
            return Ok(());
        };
        if *resolution == settings.resolution {
            self.publish_video(source.clone(), settings).await?;
        }
        Ok(())
    }

    async fn publish_video(
        &mut self,
        source: LocalVideoSource,
        settings: ShareSettings,
    ) -> Result<()> {
        let size = source.resolution();
        let bitrate = settings.bitrate(size.width, size.height);
        let fps = settings.frame_rate.fps();
        let codec = settings.encoder.codec();

        let track = self
            .room
            .publish_video_track(
                "screen",
                TrackSource::Screenshare,
                codec,
                size,
                bitrate.min(u32::MAX as u64) as u32,
                STREAM,
            )
            .await?;

        if self.stopped() {
            let _ = self.room.unpublish_track(track).await;
            return Ok(());
        }
        // Keep `minimum = 0` so str0m doesn't flood the uplink with dummy
        // padding packets on static screens; `desired` still drives probing.
        self.room.set_publisher_bwe(0, bitrate + AUDIO_HEADROOM);

        let target_bitrate = Arc::new(AtomicU64::new(bitrate));
        let force_keyframe = Arc::new(AtomicBool::new(true));
        let stop = Arc::new(AtomicBool::new(false));
        let wake = Arc::new(Notify::new());

        let enc_stop = stop.clone();
        let cancel = self.cancel.clone();
        let enc_br = target_bitrate.clone();
        let enc_kf = force_keyframe.clone();
        let enc_wake = wake.clone();
        let enc_room = self.room.clone();
        let enc_track = track;
        let mut rx = source.subscribe();

        let encode_thread = match std::thread::Builder::new()
            .name("lemon-video-encode".into())
            .spawn(move || {
                let start = |bitrate, va_ctx: Option<&gstreamer::Context>| {
                    VideoEncoder::new_with_va_context(
                        settings.encoder,
                        size.width,
                        size.height,
                        fps,
                        bitrate,
                        va_ctx,
                    )
                };
                let software = |bps| {
                    VideoEncoder::software(settings.encoder, size.width, size.height, fps, bps)
                };
                let initial_va = rx.borrow().as_ref().and_then(|f| f.va_context().cloned());
                let mut encoder = match start(bitrate, initial_va.as_ref()).or_else(|error| {
                    eprintln!("voice: encoder setup failed ({error}), trying software");
                    software(bitrate)
                }) {
                    Ok(enc) => {
                        eprintln!("voice: sharing with {}", enc.implementation());
                        enc
                    }
                    Err(e) => {
                        eprintln!("voice: could not start video encoder: {e}");
                        return;
                    }
                };
                let mut applied_br = bitrate;
                let mut ceiling = enc_br.load(Ordering::Relaxed);
                let mut policy = RatePolicy::new(bitrate, Instant::now());
                let frame_interval = Duration::from_secs_f64(1.0 / f64::from(fps));
                let mut next_at = Instant::now();
                let mut failing = false;
                let mut last_frame = None;
                let mut settle_left = 0u8;
                // Restarted encoders count from zero, and the viewer needs one clock.
                let epoch = Instant::now();

                while !cancel.is_cancelled() && !enc_stop.load(Ordering::Relaxed) {
                    if let Some(wait) = next_at.checked_duration_since(Instant::now()) {
                        std::thread::sleep(wait);
                    }
                    if enc_stop.load(Ordering::Relaxed) {
                        break;
                    }
                    let mut now = Instant::now();
                    // Grab the freshest captured frame AFTER sleeping, not 16 ms early.
                    let mut frame = rx.borrow_and_update().clone();
                    let Some(mut current) = frame.take() else {
                        // Wait for the first frame from PipeWire without busy polling.
                        RUNTIME.block_on(async {
                            tokio::select! {
                                _ = cancel.cancelled() => {}
                                _ = rx.changed() => {}
                                _ = enc_wake.notified() => {}
                            }
                        });
                        next_at = Instant::now();
                        continue;
                    };
                    if current.width != size.width || current.height != size.height {
                        next_at = now + frame_interval;
                        continue;
                    }

                    let is_same = last_frame
                        .as_ref()
                        .is_some_and(|prev| Arc::ptr_eq(prev, &current));
                    if is_same && !enc_kf.load(Ordering::Relaxed) {
                        if settle_left > 0 {
                            settle_left -= 1;
                        } else {
                            // Screen is static and CBR has settled: drop to a low
                            // keepalive rate, waking instantly on new capture or PLI.
                            let idle_until = now + IDLE_INTERVAL;
                            RUNTIME.block_on(async {
                                tokio::select! {
                                    _ = cancel.cancelled() => {}
                                    _ = rx.changed() => {}
                                    _ = enc_wake.notified() => {}
                                    _ = tokio::time::sleep_until(idle_until.into()) => {}
                                }
                            });
                            if enc_stop.load(Ordering::Relaxed) {
                                break;
                            }
                            now = Instant::now();
                            next_at = now;
                            if let Some(fresh) = rx.borrow_and_update().clone()
                                && fresh.width == size.width
                                && fresh.height == size.height
                            {
                                if !Arc::ptr_eq(&current, &fresh) {
                                    settle_left = SETTLE_FRAMES;
                                }
                                current = fresh;
                            }
                        }
                    } else if !is_same {
                        settle_left = SETTLE_FRAMES;
                    }
                    last_frame = Some(current.clone());

                    // Advance on a fixed cadence so timer jitter + encode time
                    // never drift the frame rate down; re-anchor after idle/stalls.
                    next_at = if now.saturating_duration_since(next_at) > frame_interval * 2 {
                        now + frame_interval
                    } else {
                        next_at + frame_interval
                    };

                    if cancel.is_cancelled() {
                        break;
                    }
                    if !enc_room.video_ready(enc_track) {
                        continue;
                    }
                    let keyframe_due =
                        enc_kf.swap(false, Ordering::Relaxed) || enc_room.video_needs_sync();
                    // A new ceiling is the user's choice and applies at once.
                    let new_ceiling = enc_br.load(Ordering::Relaxed);
                    let settings_moved =
                        std::mem::replace(&mut ceiling, new_ceiling) != new_ceiling;
                    let want_br = video_bitrate(new_ceiling, enc_room.egress_estimate());
                    if let Some(bps) = policy.retarget(want_br, now, keyframe_due || settings_moved)
                    {
                        encoder.set_bitrate(bps);
                        applied_br = bps;
                    }
                    if keyframe_due {
                        encoder.force_keyframe();
                    }
                    match encoder.encode_frame(&current) {
                        Ok(Some(pkt)) => {
                            failing = false;
                            let rtp_ts = (now - epoch).as_micros() as u64 * 9 / 100;
                            enc_room.write_frame(
                                &enc_track,
                                MediaTime::new(rtp_ts, Frequency::NINETY_KHZ),
                                pkt.data,
                                Transmission::Video(cancel.clone(), pkt.is_keyframe),
                            );
                        }
                        Ok(None) => {}
                        Err(e) => {
                            eprintln!("voice: video encode error: {e}");
                            if failing && encoder.software_only() {
                                break;
                            }
                            let retry = if encoder.software_only() || failing {
                                software(applied_br)
                            } else {
                                start(applied_br, current.va_context())
                                    .or_else(|_| software(applied_br))
                            };
                            failing = true;
                            match retry {
                                Ok(restarted) => {
                                    encoder = restarted;
                                    enc_kf.store(true, Ordering::Relaxed);
                                }
                                Err(e) => {
                                    eprintln!("voice: could not restart the video encoder: {e}");
                                    break;
                                }
                            }
                        }
                    }
                }
            }) {
            Ok(worker) => worker,
            Err(error) => {
                let _ = self.room.unpublish_track(track).await;
                return Err(error.into());
            }
        };

        self.video = Some(PublishedVideo {
            track,
            size,
            settings,
            target_bitrate,
            force_keyframe,
            stop,
            wake,
            encode_thread: Some(encode_thread),
        });

        if self.audio.is_none() && !self.stopped() {
            self.publish_audio().await;
        }
        Ok(())
    }

    async fn unpublish_video(&mut self) -> Result<()> {
        if let Some(mut video) = self.video.take() {
            let track = video.track;
            let encode_thread = video.encode_thread.take();
            drop(video);
            if let Some(handle) = encode_thread {
                let _ = tokio::task::spawn_blocking(move || {
                    let _ = handle.join();
                })
                .await;
            }
            self.room.unpublish_track(track).await.ok();
        }
        Ok(())
    }

    async fn publish_audio(&mut self) {
        let (capture, mut pcm_rx) = match DesktopAudio::start().await {
            Ok(pair) => pair,
            Err(error) => {
                eprintln!("voice: sharing without audio: {error}");
                return;
            }
        };
        // Release PipeWire even if the outstanding SDP exchange takes seconds.
        let capture_stop = self.cancel.child_token();
        let capture_guard = capture_stop.clone().drop_guard();
        RUNTIME.spawn(async move {
            capture_stop.cancelled().await;
            drop(capture);
        });
        if self.stopped() {
            return;
        }
        let encoder =
            match tokio::task::spawn_blocking(|| OpusEncoder::new(2, AUDIO_BITRATE, false)).await {
                Ok(Ok(encoder)) => encoder,
                Ok(Err(error)) => {
                    eprintln!("voice: desktop Opus encoder failed: {error}");
                    return;
                }
                Err(error) => {
                    eprintln!("voice: opening desktop audio failed: {error}");
                    return;
                }
            };
        if self.stopped() {
            return;
        }
        let track = match self
            .room
            .publish_audio_track(
                "screen-audio",
                TrackSource::ScreenshareAudio,
                true,
                STREAM,
                false,
            )
            .await
        {
            Ok(track) => track,
            Err(error) => {
                eprintln!("voice: sharing without audio: {error}");
                return;
            }
        };

        let stop = Arc::new(AtomicBool::new(false));
        if self.stopped() {
            let _ = self.room.unpublish_track(track).await;
            return;
        }
        let cancel = self.cancel.clone();
        let stop_enc = stop.clone();
        let room = self.room.clone();
        let pub_track = track;

        if let Err(error) = std::thread::Builder::new()
            .name("lemon-desktop-opus".into())
            .spawn(move || {
                let frame_len = FRAME_SAMPLES * 2; // 20 ms stereo
                let mut acc: Vec<i16> = Vec::with_capacity(frame_len * 2);
                while !cancel.is_cancelled() && !stop_enc.load(Ordering::Relaxed) {
                    let Some(chunk) = pcm_rx.blocking_recv() else {
                        break;
                    };
                    acc.extend_from_slice(&chunk);
                    while acc.len() >= frame_len
                        && !cancel.is_cancelled()
                        && !stop_enc.load(Ordering::Acquire)
                    {
                        if let Ok((pkt, ts)) = encoder.encode_20ms(&acc[..frame_len]) {
                            room.write_frame(
                                &pub_track,
                                MediaTime::new(ts, Frequency::FORTY_EIGHT_KHZ),
                                pkt,
                                Transmission::Desktop(cancel.clone()),
                            );
                        }
                        acc.drain(..frame_len);
                    }
                }
            })
        {
            eprintln!("voice: desktop audio worker failed: {error}");
            let _ = self.room.unpublish_track(track).await;
            return;
        }

        self.audio = Some(PublishedAudio {
            _capture: capture_guard,
            track,
            stop,
        });
    }

    async fn unpublish(&mut self) {
        if let Some(audio) = self.audio.take() {
            let track = audio.track;
            drop(audio);
            self.room.unpublish_track(track).await.ok();
        }
        let _ = self.unpublish_video().await;
    }
}
