//! Our own screen share: the captured screen and the desktop audio,
//! published to the room once the first frame arrives, so a cancelled
//! picker publishes nothing. It runs on a task of its own, so publishing
//! never holds up the room.

use futures::channel::mpsc::UnboundedSender;
use livekit::options::{AudioEncoding, TrackPublishOptions, VideoEncoding};
use livekit::prelude::*;
use livekit::webrtc::audio_source::RtcAudioSource;
use livekit::webrtc::video_source::native::NativeVideoSource;
use livekit::webrtc::video_source::{RtcVideoSource, VideoResolution};
use tokio::sync::{mpsc, watch};

use super::connection::VoiceEvent;
use super::desktop_audio::DesktopAudio;
use super::screen_capture::{CaptureEvent, PreviewFrames, ScreenCapture};
use super::share_settings::{Resolution, ShareSettings};
use super::share_upload::ShareUpload;
use crate::runtime::RUNTIME;

/// Fluxer's stream audio bitrate. Stereo music sounds no better above it,
/// and RED doubles what is sent.
const AUDIO_BITRATE: u64 = 128_000;
/// Groups the video and audio so viewers play them in sync.
const STREAM: &str = "screen_share";

/// Tells one share from the next, so the call can ignore the events of a
/// share it already stopped.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct ShareId(u64);

impl ShareId {
    pub fn next(self) -> Self {
        Self(self.0 + 1)
    }
}

/// Dropping it stops capturing at once, and unpublishes once any publish
/// under way is done.
pub struct Share {
    settings: watch::Sender<ShareSettings>,
    _capture: ScreenCapture,
}

impl Share {
    /// Opens the screen picker where the system has one. Sends
    /// [`VoiceEvent::ShareStarted`] once viewers can see it, and
    /// [`VoiceEvent::ShareEnded`] if it ends before it is dropped.
    pub fn start(
        id: ShareId,
        settings: ShareSettings,
        local: LocalParticipant,
        events: UnboundedSender<VoiceEvent>,
    ) -> Self {
        let (sender, settings) = watch::channel(settings);
        let (capture, captured) = ScreenCapture::start(settings.clone());
        let publisher = Publisher {
            id,
            local,
            events,
            settings,
            captured,
            preview: capture.preview_frames(),
            source: None,
            video: None,
            audio: None,
        };
        RUNTIME.spawn(publisher.run());
        Self {
            settings: sender,
            _capture: capture,
        }
    }

    /// Viewers see the share pause while it republishes.
    pub fn configure(&self, settings: ShareSettings) {
        self.settings.send_if_modified(|current| {
            let changed = *current != settings;
            *current = settings;
            changed
        });
    }
}

struct Publisher {
    id: ShareId,
    local: LocalParticipant,
    events: UnboundedSender<VoiceEvent>,
    /// Closes once the [`Share`] is dropped.
    settings: watch::Receiver<ShareSettings>,
    captured: mpsc::UnboundedReceiver<CaptureEvent>,
    preview: PreviewFrames,
    source: Option<(Resolution, NativeVideoSource)>,
    video: Option<PublishedVideo>,
    /// Published with the first video, and kept as the video republishes.
    audio: Option<(DesktopAudio, LocalAudioTrack)>,
}

/// The tracks are kept rather than their ids, which change when the room
/// reconnects and republishes them.
struct PublishedVideo {
    track: LocalVideoTrack,
    size: VideoResolution,
    settings: ShareSettings,
    _upload: ShareUpload,
}

impl PublishedVideo {
    /// Applies a change that only moves the bitrate ceiling to the running
    /// track, so viewers see no pause. Anything else needs a republish.
    fn retune(&mut self, settings: ShareSettings) -> bool {
        let same_stream = ShareSettings {
            limits: self.settings.limits,
            ..settings
        } == self.settings;
        let bitrate = settings.bitrate(self.size.width, self.size.height);
        if !same_stream
            || !webrtc_sys::set_sender_max_bitrate(&self.track.rtc_track().id(), Some(bitrate))
        {
            return false;
        }
        self._upload = ShareUpload::reserve(bitrate);
        self.settings = settings;
        true
    }
}

impl Publisher {
    async fn run(mut self) {
        let mut announced = false;
        loop {
            let source_changed = tokio::select! {
                event = self.captured.recv() => match event {
                    Some(CaptureEvent::Started(resolution, source)) => {
                        self.source = Some((resolution, source));
                        true
                    },
                    Some(CaptureEvent::Ended) | None => break,
                },
                changed = self.settings.changed() => match changed {
                    Ok(()) => false,
                    Err(_) => break,
                },
            };
            if let Err(error) = self.configure(source_changed).await {
                eprintln!("voice: screen share failed: {error}");
                break;
            }
            if !announced && self.video.is_some() {
                self.events
                    .unbounded_send(VoiceEvent::ShareStarted(self.id, self.preview.clone()))
                    .ok();
                announced = true;
            }
        }
        self.unpublish().await;
        if !self.stopped() {
            self.events
                .unbounded_send(VoiceEvent::ShareEnded(self.id))
                .ok();
        }
    }

    /// Whether the [`Share`] was dropped, which also ends the capture.
    fn stopped(&self) -> bool {
        self.settings.has_changed().is_err()
    }

    async fn configure(&mut self, source_changed: bool) -> RoomResult<()> {
        let settings = *self.settings.borrow_and_update();
        if !source_changed
            && let Some(video) = &mut self.video
            && (video.settings == settings || video.retune(settings))
        {
            return Ok(());
        }
        self.unpublish_video().await?;
        // A downgrade can reach the publisher before capture produces its
        // first smaller frame. Hold publication until the source matches.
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
        source: NativeVideoSource,
        settings: ShareSettings,
    ) -> RoomResult<()> {
        let size = source.video_resolution();
        let track = LocalVideoTrack::create_video_track("screen", RtcVideoSource::Native(source));
        let upload = ShareUpload::reserve(settings.bitrate(size.width, size.height));
        self.local
            .publish_track(
                LocalTrack::Video(track.clone()),
                video_options(settings, size.width, size.height),
            )
            .await?;
        self.video = Some(PublishedVideo {
            track,
            size,
            settings,
            _upload: upload,
        });
        if self.audio.is_none() && !self.stopped() {
            self.publish_audio().await;
        }
        Ok(())
    }

    async fn unpublish_video(&mut self) -> RoomResult<()> {
        if let Some(video) = &self.video {
            self.local.unpublish_track(&video.track.sid()).await?;
            self.video = None;
        }
        Ok(())
    }

    async fn publish_audio(&mut self) {
        let audio = match DesktopAudio::start().await {
            Ok(audio) => audio,
            Err(error) => {
                eprintln!("voice: sharing without audio: {error}");
                return;
            }
        };
        let track = LocalAudioTrack::create_audio_track(
            "screen-audio",
            RtcAudioSource::Native(audio.source()),
        );
        let options = TrackPublishOptions {
            source: TrackSource::ScreenshareAudio,
            audio_encoding: Some(AudioEncoding {
                max_bitrate: AUDIO_BITRATE,
            }),
            red: true,
            dtx: false,
            stream: STREAM.into(),
            ..Default::default()
        };
        match self
            .local
            .publish_track(LocalTrack::Audio(track.clone()), options)
            .await
        {
            Ok(_) => self.audio = Some((audio, track)),
            Err(error) => eprintln!("voice: sharing without audio: {error}"),
        }
    }

    /// The desktop audio stops first, so it never plays on while the room
    /// is slow to answer.
    async fn unpublish(&mut self) {
        let audio = self.audio.take().map(|(capture, track)| {
            drop(capture);
            track
        });
        if let Some(video) = &self.video {
            self.local.unpublish_track(&video.track.sid()).await.ok();
        }
        if let Some(track) = audio {
            self.local.unpublish_track(&track.sid()).await.ok();
        }
    }
}

pub(super) fn video_options(
    settings: ShareSettings,
    width: u32,
    height: u32,
) -> TrackPublishOptions {
    TrackPublishOptions {
        source: TrackSource::Screenshare,
        video_codec: settings.encoder.codec(),
        video_encoder: settings.encoder.backend(),
        video_encoding: Some(VideoEncoding {
            max_bitrate: settings.bitrate(width, height),
            max_framerate: f64::from(settings.frame_rate.fps()),
        }),
        simulcast: false,
        stream: STREAM.into(),
        ..Default::default()
    }
}
