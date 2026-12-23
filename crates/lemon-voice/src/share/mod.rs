use std::time::{Duration, Instant};

use crate::lifecycle::{AudioRetry, Transmission};
use anyhow::Result;
use futures::channel::mpsc::UnboundedSender;
use str0m::media::{Frequency, MediaTime};
use tokio::sync::{mpsc, watch};
use tokio_util::sync::{CancellationToken, DropGuard};

use crate::audio::desktop_audio::{DesktopAudio, SharedSound};
use crate::audio::opus::{FRAME_SAMPLES, OpusEncoder};
use crate::connection::VoiceEvent;
use crate::rtc::room::{LiveKitRoom, PublishedTrack};
use crate::share::rate_controller::RateController;
use crate::types::TrackSource;
use lemon_video::{
    CaptureEvent, CaptureTarget, LocalVideoSource, PreviewFrames, Resolution, ScreenCapture,
    ShareSettings,
};

mod audio_worker;
mod frame_pacer;
pub(crate) mod rate_controller;
mod video_worker;
use audio_worker::{AudioInput, AudioWorker};
use video_worker::VideoWorker;
const STREAM: &str = "screen_share";
const RESIZE_SETTLES: Duration = Duration::from_millis(250);
const RESIZE_SHOWN_WITHIN: Duration = Duration::from_secs(2);

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct ShareId(u64);

impl ShareId {
    pub fn next(self) -> Self {
        Self(self.0 + 1)
    }
}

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
        target: CaptureTarget,
        room: LiveKitRoom,
        events: UnboundedSender<VoiceEvent>,
        cancel: CancellationToken,
    ) -> Self {
        let (sender, settings_rx) = watch::channel(settings);
        let (keyframe_tx, keyframe_rx) = watch::channel(None);
        let (capture, captured) = ScreenCapture::start(settings_rx.clone(), target.clone());
        let publisher = Publisher {
            id,
            target,
            room,
            events,
            settings: settings_rx,
            captured,
            cancel: cancel.clone(),
            preview: capture.preview_frames(),
            keyframe_rx,
            source: None,
            resizing: None,
            video: None,
            audio: None,
            audio_retry: Default::default(),
        };
        tokio::spawn(publisher.run());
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
    target: CaptureTarget,
    room: LiveKitRoom,
    events: UnboundedSender<VoiceEvent>,
    settings: watch::Receiver<ShareSettings>,
    captured: mpsc::UnboundedReceiver<CaptureEvent>,
    preview: PreviewFrames,
    keyframe_rx: watch::Receiver<Option<PublishedTrack>>,
    source: Option<(Resolution, LocalVideoSource)>,
    resizing: Option<Resizing>,
    video: Option<VideoWorker>,
    audio: Option<AudioWorker>,
    audio_retry: AudioRetry,
}

// Each new size restarts the stream, so a window being dragged waits until it rests.
#[derive(Clone, Copy)]
struct Resizing {
    began: Instant,
    settles: Instant,
}

impl Resizing {
    fn next(previous: Option<Self>, now: Instant) -> Self {
        let began = previous.map_or(now, |resizing| resizing.began);
        Self {
            began,
            settles: (now + RESIZE_SETTLES).min(began + RESIZE_SHOWN_WITHIN),
        }
    }

    async fn settled(resizing: Option<Self>) {
        match resizing {
            Some(resizing) => tokio::time::sleep_until(resizing.settles.into()).await,
            None => std::future::pending().await,
        }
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
                    if self.video.as_ref().is_some_and(VideoWorker::is_finished) { break; }
                    self.check_audio().await;
                    continue;
                }
                event = self.captured.recv() => match event {
                    Some(CaptureEvent::Started(resolution, source)) => {
                        let resized = self.video.is_some()
                            && self.source.as_ref().is_some_and(|(old, _)| *old == resolution);
                        self.source = Some((resolution, source));
                        if resized {
                            self.resizing = Some(Resizing::next(self.resizing, Instant::now()));
                            continue;
                        }
                        true
                    }
                    Some(CaptureEvent::Ended) | None => break,
                },
                () = Resizing::settled(self.resizing) => true,
                changed = self.settings.changed() => match changed {
                    Ok(()) => false,
                    Err(_) => break,
                },
                Ok(()) = self.keyframe_rx.changed() => {
                    let Some(track) = *self.keyframe_rx.borrow_and_update() else { continue };
                    if let Some(video) = &self.video {
                        video.request_keyframe(track);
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
        if source_changed {
            self.resizing = None;
        }
        let Some((resolution, source)) = self.source.clone() else {
            return Ok(());
        };
        // Viewers keep the old picture until the capture catches up.
        if resolution != settings.resolution {
            return Ok(());
        }
        if !source_changed
            && let Some(video) = &mut self.video
            && video.retune(&self.room, settings)
        {
            return Ok(());
        }
        self.resizing = None;
        self.unpublish_video().await;
        if self.stopped() {
            return Ok(());
        }
        self.publish_video(source, settings).await
    }

    async fn publish_video(
        &mut self,
        source: LocalVideoSource,
        settings: ShareSettings,
    ) -> Result<()> {
        let size = source.resolution();
        let bitrate = settings.bitrate(size.width, size.height);
        let codec = settings.encoder.codec();

        let track = self
            .room
            .publish_video_track(
                "screen",
                TrackSource::Screenshare,
                codec,
                size,
                bitrate.min(u64::from(u32::MAX)) as u32,
                STREAM,
            )
            .await?;

        if self.stopped() {
            let _ = self.room.unpublish_track(track).await;
            return Ok(());
        }
        // Above zero, str0m pads a still screen with dummy packets.
        self.room
            .set_publisher_bwe(0, RateController::probe_target(bitrate));

        match VideoWorker::start(
            self.room.clone(),
            track,
            source,
            settings,
            self.cancel.child_token(),
        ) {
            Ok(worker) => self.video = Some(worker),
            Err(error) => {
                let _ = self.room.unpublish_track(track).await;
                return Err(error.into());
            }
        }
        if self.audio.is_none() && !self.stopped() && self.audio_retry.can_start(Instant::now()) {
            self.publish_audio().await;
        }
        Ok(())
    }

    async fn unpublish_video(&mut self) {
        if let Some(video) = self.video.take() {
            let track = video.stop().await;
            let _ = self.room.unpublish_track(track).await;
        }
    }
    async fn check_audio(&mut self) {
        if self.audio.as_ref().is_some_and(AudioWorker::is_finished) {
            self.audio_failed();
            self.unpublish_audio().await;
        } else if self.video.is_some()
            && self.audio.is_none()
            && self.audio_retry.ready(Instant::now())
            && !self.stopped()
        {
            self.publish_audio().await;
        }
    }

    fn audio_failed(&mut self) {
        self.audio_retry.failed(Instant::now());
        let _ = self
            .events
            .unbounded_send(VoiceEvent::ShareAudioUnavailable(self.id, true));
    }

    async fn open_audio(&self) -> Result<AudioInput> {
        let sound = match &self.target {
            CaptureTarget::Window(id) => {
                let id = id.clone();
                let app = tokio::task::spawn_blocking(move || lemon_video::window_app(&id));
                SharedSound::App(app.await??)
            }
            CaptureTarget::Ask | CaptureTarget::Screen(_) => SharedSound::AllButVoices,
        };
        AudioInput::open(sound, self.cancel.child_token()).await
    }

    async fn publish_audio(&mut self) {
        let input = match self.open_audio().await {
            Ok(input) => input,
            Err(error) => {
                eprintln!("voice: sharing without audio: {error}");
                self.audio_failed();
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
                self.audio_failed();
                return;
            }
        };

        if self.stopped() {
            let _ = self.room.unpublish_track(track).await;
            return;
        }

        match input.start(self.room.clone(), track) {
            Ok(worker) => {
                self.audio = Some(worker);
                let _ = self
                    .events
                    .unbounded_send(VoiceEvent::ShareAudioUnavailable(self.id, false));
            }
            Err(error) => {
                eprintln!("voice: desktop audio worker failed: {error}");
                self.audio_failed();
                let _ = self.room.unpublish_track(track).await;
            }
        }
    }
    async fn unpublish_audio(&mut self) {
        if let Some(audio) = self.audio.take() {
            let track = audio.stop().await;
            let _ = self.room.unpublish_track(track).await;
        }
    }
    async fn unpublish(&mut self) {
        self.unpublish_audio().await;
        self.unpublish_video().await;
    }
}
