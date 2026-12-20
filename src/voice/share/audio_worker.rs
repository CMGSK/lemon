//! Prepare the capture and codec before advertising a desktop audio track.
use super::*;
use crate::voice::desktop_audio::Chunk;
use crate::voice::lifecycle::Worker;
/// Fluxer's stream audio bitrate.
const AUDIO_BITRATE: u64 = 128_000;

pub(super) struct AudioInput {
    pcm_rx: mpsc::Receiver<Chunk>,
    encoder: OpusEncoder,
    cancel: CancellationToken,
    guard: DropGuard,
}
pub(super) struct AudioWorker {
    guard: DropGuard,
    track: PublishedTrack,
    thread: Worker,
}
impl AudioInput {
    pub(super) async fn open(cancel: CancellationToken) -> Result<Self> {
        let (capture, pcm_rx) = tokio::select! {
            _ = cancel.cancelled() => anyhow::bail!("share stopped during desktop audio setup"),
            opened = DesktopAudio::start() => opened.map_err(anyhow::Error::msg)?,
        };
        let capture_stop = cancel.clone();
        let guard = cancel.clone().drop_guard();
        RUNTIME.spawn(async move {
            capture_stop.cancelled().await;
            drop(capture);
        });
        let encoder =
            tokio::task::spawn_blocking(|| OpusEncoder::new(2, AUDIO_BITRATE, false)).await??;
        Ok(Self {
            pcm_rx,
            encoder,
            cancel,
            guard,
        })
    }
    pub(super) fn start(
        self,
        room: LiveKitRoom,
        track: PublishedTrack,
    ) -> std::io::Result<AudioWorker> {
        let Self {
            mut pcm_rx,
            encoder,
            cancel,
            guard,
        } = self;
        let thread = std::thread::Builder::new()
            .name("lemon-desktop-opus".into())
            .spawn(move || {
                let frame_len = FRAME_SAMPLES * 2; // 20 ms stereo
                let mut pcm = PendingPcm::new(Instant::now());
                while !cancel.is_cancelled() {
                    let Some(chunk) = pcm_rx.blocking_recv() else {
                        break;
                    };
                    let captured = chunk.captured;
                    pcm.append(chunk, Instant::now());
                    while pcm.samples.len() >= frame_len && !cancel.is_cancelled() {
                        let Ok((pkt, ts)) = encoder.encode_20ms_float(&pcm.samples[..frame_len])
                        else {
                            tracing::warn!("voice: desktop Opus encoder failed");
                            return;
                        };
                        if pcm.expired(Instant::now()) {
                            pcm.samples.clear();
                            break;
                        }
                        room.write_frame(
                            &track,
                            MediaTime::new(ts, Frequency::FORTY_EIGHT_KHZ),
                            pkt,
                            Transmission::Desktop(cancel.clone()),
                        );
                        pcm.samples.drain(..frame_len);
                        pcm.oldest = captured;
                    }
                }
            })?;
        Ok(AudioWorker {
            track,
            guard,
            thread: Worker::new(thread),
        })
    }
}
impl AudioWorker {
    pub(super) fn is_finished(&self) -> bool {
        self.thread.is_finished()
    }
    pub(super) async fn stop(self) -> PublishedTrack {
        drop(self.guard);
        self.thread.join().await;
        self.track
    }
}

// Capture begins before signaling. Never send pre-publication PCM or
// splice a partial old frame into the first frame after a stall.
struct PendingPcm {
    started: Instant,
    oldest: Instant,
    samples: Vec<f32>,
}
impl PendingPcm {
    fn new(started: Instant) -> Self {
        Self {
            started,
            oldest: started,
            samples: Vec::with_capacity(FRAME_SAMPLES * 4),
        }
    }
    fn expired(&self, now: Instant) -> bool {
        now.saturating_duration_since(self.oldest) > Duration::from_millis(100)
    }
    fn append(&mut self, chunk: Chunk, now: Instant) {
        if self.expired(now) {
            self.samples.clear();
        }
        if chunk.captured < self.started
            || now.saturating_duration_since(chunk.captured) > Duration::from_millis(100)
        {
            return;
        }
        if self.samples.is_empty() {
            self.oldest = chunk.captured;
        }
        self.samples.extend_from_slice(&chunk.samples);
    }
}

#[test]
fn publication_and_stalls_discard_stale_desktop_pcm() {
    let now = Instant::now();
    let mut pcm = PendingPcm::new(now);
    let chunk = |captured, n| Chunk {
        captured,
        samples: vec![n; 2],
    };
    pcm.append(chunk(now - Duration::from_millis(5), 1.0), now);
    assert!(pcm.samples.is_empty());
    pcm.append(chunk(now, 2.0), now);
    let later = now + Duration::from_millis(150);
    pcm.append(chunk(now, 3.0), later);
    pcm.append(chunk(later, 4.0), later);
    assert_eq!(pcm.samples, [4.0, 4.0]);
}

#[tokio::test]
async fn capture_exit_is_observable_and_retires_only_the_audio_worker() {
    let (room, _ws) = crate::voice::rtc::room::loopback_room().await;
    let share = CancellationToken::new();
    let cancel = share.child_token();
    let (tx, pcm_rx) = mpsc::channel(1);
    let input = AudioInput {
        pcm_rx,
        encoder: OpusEncoder::new(2, AUDIO_BITRATE, false).unwrap(),
        cancel: cancel.clone(),
        guard: cancel.clone().drop_guard(),
    };
    let track = crate::voice::rtc::room::test_track();
    let worker = input.start(room.clone(), track).unwrap();
    drop(tx);
    tokio::time::timeout(Duration::from_secs(2), async {
        while !worker.is_finished() {
            tokio::task::yield_now().await;
        }
    })
    .await
    .unwrap();
    assert_eq!(worker.stop().await, track);
    assert!(cancel.is_cancelled());
    assert!(!share.is_cancelled());
    room.close().await;
}
