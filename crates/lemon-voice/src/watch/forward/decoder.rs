use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Receiver, RecvTimeoutError};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use str0m::format::Codec;
use str0m::media::{MediaData, Mid};

use super::delivery::Gate;
use super::metrics::Metrics;
use super::recovery::Recovery;
use crate::rtc::peer::MediaLease;
use crate::rtc::room::LiveKitRoom;
use lemon_video::{DecodedVideoFrame, Nv12Frame, VideoDecoder};

const IDLE: Duration = Duration::from_millis(250);
const MAX_QUEUED: Duration = Duration::from_millis(150);

pub(super) type Packet = (Box<MediaData>, MediaLease);

pub(super) struct DecodeLoop {
    room: LiveKitRoom,
    mid: Mid,
    gate: Arc<Gate>,
    metrics: Metrics,
    decoder: Option<(Codec, VideoDecoder)>,
    decoded_any: Arc<AtomicBool>,
    recovery: Recovery,
    decrypt_failures: u64,
}

impl DecodeLoop {
    pub fn new(room: LiveKitRoom, mid: Mid, gate: Arc<Gate>, metrics: Metrics) -> Self {
        Self {
            room,
            mid,
            gate,
            metrics,
            decoder: None,
            decoded_any: Arc::default(),
            recovery: Recovery::new(Instant::now()),
            decrypt_failures: 0,
        }
    }

    pub fn spawn(
        mut self,
        packets: Receiver<Packet>,
        stop: Arc<AtomicBool>,
    ) -> std::io::Result<std::thread::JoinHandle<()>> {
        std::thread::Builder::new()
            .name("lemon-video-decode".into())
            .spawn(move || self.run(&packets, &stop))
    }

    fn run(&mut self, packets: &Receiver<Packet>, stop: &AtomicBool) {
        while !stop.load(Ordering::Relaxed) {
            if let Some((_, decoder)) = &self.decoder
                && (decoder.failed() || self.recovery.stalled())
            {
                self.drop_decoder();
            }
            match packets.recv_timeout(IDLE) {
                Ok((media, lease)) => self.decode(*media, &lease),
                Err(RecvTimeoutError::Timeout) => self.request_keyframe(Instant::now(), true),
                Err(RecvTimeoutError::Disconnected) => break,
            }
        }
    }

    fn decode(&mut self, media: MediaData, lease: &MediaLease) {
        let counters = self.metrics.counters.clone();
        let now = Instant::now();
        let expired = now.saturating_duration_since(lease.received) > MAX_QUEUED;
        if expired || !media.contiguous {
            self.recovery.gap();
        }
        self.request_keyframe(now, false);
        counters.received_frames.fetch_add(1, Ordering::Relaxed);

        let codec = media.params.spec().codec;
        let Ok(plain) = self.room.decrypt_video(codec, &media.data) else {
            self.decrypt_failed(codec, media.data.len());
            return;
        };
        let keyframe = lemon_video::is_keyframe(codec, plain.as_deref().unwrap_or(&media.data));
        if expired || !self.recovery.admit(now, keyframe) {
            if expired || self.decoded_any.load(Ordering::Acquire) {
                counters.frames_dropped.fetch_add(1, Ordering::Relaxed);
            }
            return;
        }

        if self.decoder.as_ref().is_none_or(|(open, _)| *open != codec) {
            self.open_decoder(codec, &media);
        }
        let Some((_, decoder)) = &mut self.decoder else {
            return;
        };
        if keyframe {
            counters.key_frames.fetch_add(1, Ordering::Relaxed);
        }
        counters
            .submitted_at
            .store(counters.now(), Ordering::Relaxed);
        self.recovery
            .submitted(now, counters.frames.load(Ordering::Relaxed));
        let pts_ns = ((u128::from(media.time.numer()) * 1_000_000_000) / 90_000) as u64;
        let pushed = match plain {
            Some(bytes) => decoder.push_received(bytes, pts_ns, lease.received),
            None => decoder.push_received(media.data, pts_ns, lease.received),
        };
        if let Err(error) = pushed {
            eprintln!("voice: video decode error: {error}");
            self.drop_decoder();
            self.request_keyframe(Instant::now(), false);
        }
    }

    fn open_decoder(&mut self, codec: Codec, media: &MediaData) {
        self.decoder = None;
        self.decoded_any.store(false, Ordering::Release);
        let software = self.recovery.opening(codec);
        match VideoDecoder::open(codec, software, self.deliver()) {
            Ok(decoder) => {
                let format = media.params.spec().format.to_string();
                self.metrics.decoder_opened(codec, &format, &decoder);
                self.decoder = Some((codec, decoder));
            }
            Err(error) => {
                self.recovery.failed(Instant::now(), None);
                eprintln!("voice: failed to open video decoder for {codec:?}: {error}");
            }
        }
    }

    fn deliver(&self) -> impl Fn(DecodedVideoFrame) + Send + Sync + 'static {
        let (metrics, gate) = (self.metrics.clone(), self.gate.clone());
        let decoded_any = self.decoded_any.clone();
        let shown = Mutex::new(None);
        move |decoded| {
            decoded_any.store(true, Ordering::Release);
            let decode_time = decoded.decode_time;
            let picture = ((decoded.width, decoded.height), decoded.dmabuf.is_some());
            let converting = Instant::now();
            let frame = Arc::new(Nv12Frame::from_decoded(decoded));
            metrics.counters.decoded(decode_time, converting.elapsed());
            if let Ok(mut shown) = shown.lock()
                && shown.replace(picture) != Some(picture)
            {
                metrics.picture_changed(picture);
            }
            gate.deliver(frame);
        }
    }

    fn drop_decoder(&mut self) {
        if let Some((codec, decoder)) = self.decoder.take() {
            self.recovery
                .failed(Instant::now(), decoder.hardware().then_some(codec));
        }
    }

    fn request_keyframe(&mut self, now: Instant, idle: bool) {
        let decoded = self.decoded_any.load(Ordering::Acquire);
        if self.recovery.request_due(now, decoded, idle) {
            self.room.request_keyframe(self.mid);
        }
    }

    fn decrypt_failed(&mut self, codec: Codec, bytes: usize) {
        self.decrypt_failures += 1;
        let failures = self.decrypt_failures;
        if failures.is_power_of_two() {
            eprintln!(
                "voice: {failures} video frames failed to decrypt (last: {codec:?}, {bytes} bytes)"
            );
        }
    }
}
