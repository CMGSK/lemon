//! Screen encoder worker. No publication or SDP operations run here.
use super::*;
use crate::voice::lifecycle::Worker;
/// The stream audio, the mic and packet headers, kept out of the estimate
/// before video takes the rest.
const AUDIO_RESERVE: u64 = 300_000;
/// Below this a screen is unreadable, so video stops yielding to congestion.
const MIN_VIDEO_BITRATE: u64 = 250_000;
/// Extra frames sent at full rate after motion stops so CBR sharpens static text.
const SETTLE_FRAMES: u8 = 3;
/// Keepalive encode cadence while the captured screen has not changed at all.
const IDLE_INTERVAL: Duration = Duration::from_millis(500);
pub(super) struct VideoWorker {
    track: PublishedTrack,
    size: VideoResolution,
    settings: ShareSettings,
    target_bitrate: Arc<AtomicU64>,
    force_keyframe: Arc<AtomicBool>,
    _stop: DropGuard,
    wake: Arc<Notify>,
    encode_thread: Worker,
}

impl VideoWorker {
    /// Applies a bitrate-ceiling-only change in place with zero viewer pause.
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
        self.target_bitrate.store(bitrate, Ordering::Relaxed);
        room.set_publisher_bwe(0, bitrate + AUDIO_HEADROOM);
        self.wake.notify_one();
        self.settings = settings;
        true
    }

    pub(super) fn is_finished(&self) -> bool {
        self.encode_thread.is_finished()
    }
    pub(super) fn request_keyframe(&self, track: PublishedTrack) {
        if self.track == track {
            self.force_keyframe.store(true, Ordering::Relaxed);
            self.wake.notify_one();
        }
    }
    pub(super) async fn stop(self) -> PublishedTrack {
        drop(self._stop);
        self.encode_thread.join().await;
        self.track
    }
    pub(super) fn start(
        room: LiveKitRoom,
        track: PublishedTrack,
        source: LocalVideoSource,
        settings: ShareSettings,
        cancel: CancellationToken,
    ) -> std::io::Result<Self> {
        let size = source.resolution();
        let bitrate = settings.bitrate(size.width, size.height);
        let fps = settings.frame_rate.fps();
        let target_bitrate = Arc::new(AtomicU64::new(bitrate));
        let force_keyframe = Arc::new(AtomicBool::new(true));
        let wake = Arc::new(Notify::new());

        let guard = cancel.clone().drop_guard();
        let enc_br = target_bitrate.clone();
        let enc_kf = force_keyframe.clone();
        let enc_wake = wake.clone();
        let enc_room = room;
        let enc_track = track;
        let mut rx = source.subscribe();

        let encode_thread = std::thread::Builder::new()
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

                while !cancel.is_cancelled() {
                    if let Some(wait) = next_at.checked_duration_since(Instant::now()) {
                        std::thread::sleep(wait);
                    }
                    if cancel.is_cancelled() {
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
                            if cancel.is_cancelled() {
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
            })?;
        Ok(Self {
            track,
            size,
            settings,
            target_bitrate,
            force_keyframe,
            _stop: guard,
            wake,
            encode_thread: Worker::new(encode_thread),
        })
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
