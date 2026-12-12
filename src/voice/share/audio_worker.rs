//! Prepare the capture and codec before advertising a desktop audio track.
use super::*;
use crate::voice::lifecycle::Worker;
/// Fluxer's stream audio bitrate.
const AUDIO_BITRATE: u64 = 128_000;

pub(super) struct AudioInput {
    pcm_rx: mpsc::Receiver<Vec<i16>>,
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
                let mut acc: Vec<i16> = Vec::with_capacity(frame_len * 2);
                while !cancel.is_cancelled() {
                    let Some(chunk) = pcm_rx.blocking_recv() else {
                        break;
                    };
                    acc.extend_from_slice(&chunk);
                    while acc.len() >= frame_len && !cancel.is_cancelled() {
                        if let Ok((pkt, ts)) = encoder.encode_20ms(&acc[..frame_len]) {
                            room.write_frame(
                                &track,
                                MediaTime::new(ts, Frequency::FORTY_EIGHT_KHZ),
                                pkt,
                                Transmission::Desktop(cancel.clone()),
                            );
                        }
                        acc.drain(..frame_len);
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
    pub(super) async fn stop(self) -> PublishedTrack {
        drop(self.guard);
        self.thread.join().await;
        self.track
    }
}
