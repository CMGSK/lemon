use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::time::Instant;

use anyhow::Result;
use str0m::media::{Frequency, MediaTime};
use tokio::sync::Notify;
use tokio_util::sync::{CancellationToken, DropGuard};

use super::frame_pacer::FramePacer;
use super::rate_controller::RateController;
use crate::lifecycle::{Transmission, Worker};
use crate::rtc::room::{LiveKitRoom, PublishedTrack};
use lemon_video::{CapturedFrame, LocalVideoSource, ShareSettings, VideoEncoder, VideoResolution};

pub(super) struct Controls {
    pub target_bitrate: AtomicU64,
    pub force_keyframe: AtomicBool,
    pub wake: Notify,
}

impl Controls {
    pub(super) fn new(bitrate: u64) -> Self {
        Self {
            target_bitrate: AtomicU64::new(bitrate),
            force_keyframe: AtomicBool::new(true),
            wake: Notify::new(),
        }
    }
}

pub(super) struct VideoWorker {
    track: PublishedTrack,
    size: VideoResolution,
    settings: ShareSettings,
    controls: Arc<Controls>,
    stop: DropGuard,
    encode_thread: Worker,
}

impl VideoWorker {
    pub(super) fn start(
        room: LiveKitRoom,
        track: PublishedTrack,
        source: LocalVideoSource,
        settings: ShareSettings,
        cancel: CancellationToken,
    ) -> std::io::Result<Self> {
        let size = source.resolution();
        let bitrate = settings.bitrate(size.width, size.height);
        let controls = Arc::new(Controls::new(bitrate));
        let stop = cancel.clone().drop_guard();
        let mut pacer = FramePacer::new(
            source.subscribe(),
            size,
            settings.frame_rate.fps(),
            controls.clone(),
            cancel.clone(),
            tokio::runtime::Handle::current(),
        );
        let encoding = Encoding {
            room,
            track,
            size,
            settings,
            controls: controls.clone(),
            cancel,
        };
        let encode_thread = std::thread::Builder::new()
            .name("lemon-video-encode".into())
            .spawn(move || {
                if let Err(error) = encoding.run(&mut pacer, bitrate) {
                    eprintln!("voice: screen share encoding stopped: {error:#}");
                }
            })?;
        Ok(Self {
            track,
            size,
            settings,
            controls,
            stop,
            encode_thread: Worker::new(encode_thread),
        })
    }

    pub(super) fn retune(&mut self, room: &LiveKitRoom, settings: ShareSettings) -> bool {
        if self.settings == settings {
            return true;
        }
        let same_stream = ShareSettings {
            limits: self.settings.limits,
            ..settings
        } == self.settings;
        if !same_stream {
            return false;
        }
        let bitrate = settings.bitrate(self.size.width, self.size.height);
        self.controls
            .target_bitrate
            .store(bitrate, Ordering::Relaxed);
        room.set_publisher_bwe(0, RateController::probe_target(bitrate));
        self.controls.wake.notify_one();
        self.settings = settings;
        true
    }

    pub(super) fn is_finished(&self) -> bool {
        self.encode_thread.is_finished()
    }

    pub(super) fn request_keyframe(&self, track: PublishedTrack) {
        if self.track == track {
            self.controls.force_keyframe.store(true, Ordering::Relaxed);
            self.controls.wake.notify_one();
        }
    }

    pub(super) async fn stop(self) -> PublishedTrack {
        drop(self.stop);
        self.encode_thread.join().await;
        self.track
    }
}

struct Encoding {
    room: LiveKitRoom,
    track: PublishedTrack,
    size: VideoResolution,
    settings: ShareSettings,
    controls: Arc<Controls>,
    cancel: CancellationToken,
}

impl Encoding {
    fn run(&self, pacer: &mut FramePacer, bitrate: u64) -> Result<()> {
        let mut encoder = self.open_encoder(pacer.peek().as_deref(), bitrate)?;
        eprintln!("voice: sharing with {}", encoder.implementation());
        let mut rate = RateController::new(bitrate, Instant::now());
        let mut failing = false;
        let epoch = Instant::now();

        while let Some((frame, now)) = pacer.next() {
            if !self.room.video_ready(self.track) {
                continue;
            }
            let keyframe_due = self.controls.force_keyframe.swap(false, Ordering::Relaxed)
                || self.room.video_needs_sync();
            let target = self.controls.target_bitrate.load(Ordering::Relaxed);
            let estimate = self.room.egress_estimate();
            if let Some(bitrate) = rate.update(target, estimate, now, keyframe_due) {
                encoder.set_bitrate(bitrate);
            }
            if keyframe_due {
                encoder.force_keyframe();
            }
            match encoder.encode_frame(&frame) {
                Ok(packet) => {
                    failing = false;
                    let rtp_time = (now - epoch).as_micros() as u64 * 9 / 100;
                    self.room.write_frame(
                        &self.track,
                        MediaTime::new(rtp_time, Frequency::NINETY_KHZ),
                        packet.data,
                        Transmission::Video(self.cancel.clone(), packet.is_keyframe),
                    );
                }
                Err(error) if failing && encoder.software_only() => return Err(error),
                Err(error) => {
                    eprintln!("voice: video encode error: {error}");
                    encoder = if failing || encoder.software_only() {
                        self.open_software(rate.configured())?
                    } else {
                        self.open_encoder(Some(&frame), rate.configured())?
                    };
                    failing = true;
                    self.controls.force_keyframe.store(true, Ordering::Relaxed);
                }
            }
        }
        Ok(())
    }

    fn open_encoder(&self, frame: Option<&CapturedFrame>, bitrate: u64) -> Result<VideoEncoder> {
        VideoEncoder::new_with_va_context(
            self.settings.encoder,
            self.size.width,
            self.size.height,
            self.settings.frame_rate.fps(),
            bitrate,
            frame.and_then(CapturedFrame::va_context),
        )
        .or_else(|error| {
            eprintln!("voice: encoder setup failed ({error}), trying software");
            self.open_software(bitrate)
        })
    }

    fn open_software(&self, bitrate: u64) -> Result<VideoEncoder> {
        VideoEncoder::software(
            self.settings.encoder,
            self.size.width,
            self.size.height,
            self.settings.frame_rate.fps(),
            bitrate,
        )
    }
}
