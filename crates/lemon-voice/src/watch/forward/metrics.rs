use super::*;
const NO_JITTER_BUFFER: u64 = u64::MAX;

pub(super) struct Counters {
    origin: Instant,
    pub(super) received_at: AtomicU64,
    pub(super) submitted_at: AtomicU64,
    pub(super) decoded_at: AtomicU64,
    pub(super) presented_at: AtomicU64,
    pub(super) imports: AtomicU64,
    pub(super) uploads: AtomicU64,
    pub(super) frames: AtomicU64,
    pub(super) received_frames: AtomicU64,
    pub(super) decode_nanos: AtomicU64,
    pub(super) convert_nanos: AtomicU64,
    pub(super) shown: AtomicU64,
    pub(super) frames_dropped: AtomicU32,
    pub(super) freezes: AtomicU32,
    pub(super) freeze_nanos: AtomicU64,
    pub(super) jitter_buffer_nanos: AtomicU64,
    pub(super) key_frames: AtomicU32,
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
    pub(super) fn now(&self) -> u64 {
        self.origin.elapsed().as_millis() as u64 + 1
    }
    pub(super) fn decoded(&self, decode_time: Duration, convert_time: Duration) {
        self.decoded_at.store(self.now(), Ordering::Relaxed);
        self.frames.fetch_add(1, Ordering::Relaxed);
        self.decode_nanos
            .fetch_add(decode_time.as_nanos() as u64, Ordering::Relaxed);
        self.convert_nanos
            .fetch_add(convert_time.as_nanos() as u64, Ordering::Relaxed);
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

#[derive(Clone, Default)]
pub(crate) struct Metrics {
    pub(super) counters: Arc<Counters>,
    pub(super) snapshot: Arc<Mutex<Snapshot>>,
}
impl Metrics {
    pub(super) fn report(
        &self,
        track_sid: TrackSid,
        streamer: ParticipantIdentity,
        events: UnboundedSender<VoiceEvent>,
        stats_stop: Arc<AtomicBool>,
    ) -> JoinHandle<()> {
        let stats_snap = self.snapshot.clone();
        let stats_counters = self.counters.clone();
        tokio::spawn(async move {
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
        })
    }

    pub(super) fn decoder_opened(&self, codec: Codec, format: &str, decoder: &VideoDecoder) {
        if let Ok(mut snap) = self.snapshot.lock() {
            snap.video_codec = Some(stats::codec_label(&codec.to_string(), format));
            snap.decoder = Some(decoder.implementation().to_owned());
            snap.hardware = Some(decoder.hardware());
        }
    }

    pub(super) fn picture_changed(&self, (size, dmabuf): ((u32, u32), bool)) {
        if let Ok(mut snap) = self.snapshot.lock() {
            snap.resolution = Some(size);
            snap.dmabuf = Some(dmabuf);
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
