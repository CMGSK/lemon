//! Who is talking, measured here: the server's active speakers arrive up to
//! two seconds late. Thresholds and the release follow Fluxer's client.

use std::collections::{HashMap, HashSet};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use futures::StreamExt as _;
use livekit::prelude::*;
use livekit::webrtc::audio_stream::native::NativeAudioStream;
use livekit::webrtc::stats::RtcStats;
use tokio::task::JoinHandle;

/// How long someone still counts as talking after going quiet.
const RELEASE: Duration = Duration::from_millis(220);
/// Senders suppress noise, so a remote mic is silent between words.
const REMOTE_LEVEL: f64 = 0.0003;
/// Our own mic idles around 0.0003 and speech reaches 0.006 and up.
const LOCAL_LEVEL: f64 = 0.003;

/// Keyed by voice connection id.
#[derive(Default)]
pub(super) struct Speaking {
    heard: Arc<Mutex<HashMap<String, Instant>>>,
    taps: HashMap<String, JoinHandle<()>>,
    current: HashSet<String>,
}

impl Speaking {
    /// Listens to a remote microphone's decoded audio.
    pub fn tap(&mut self, connection_id: String, track: &RemoteAudioTrack) {
        let (heard, id) = (self.heard.clone(), connection_id.clone());
        let mut stream = NativeAudioStream::new(track.rtc_track(), 48_000, 1);
        let tap = tokio::spawn(async move {
            while let Some(frame) = stream.next().await {
                if rms(&frame.data) >= REMOTE_LEVEL {
                    heard.lock().unwrap().insert(id.clone(), Instant::now());
                }
            }
        });
        if let Some(old) = self.taps.insert(connection_id, tap) {
            old.abort();
        }
    }

    pub fn untap(&mut self, connection_id: &str) {
        if let Some(tap) = self.taps.remove(connection_id) {
            tap.abort();
        }
    }

    /// `PlatformAudio` never hands its samples to the track, so our own level
    /// comes from the mic's stats.
    pub async fn sample_mic(&self, connection_id: &str, mic: &LocalAudioTrack) {
        let Ok(stats) = mic.get_stats().await else {
            return;
        };
        let loud = stats.iter().any(|stats| {
            matches!(stats, RtcStats::MediaSource(source) if source.audio.audio_level >= LOCAL_LEVEL)
        });
        if loud {
            let mut heard = self.heard.lock().unwrap();
            heard.insert(connection_id.to_owned(), Instant::now());
        }
    }

    /// Who is talking now, if that changed.
    pub fn changed(&mut self) -> Option<HashSet<String>> {
        let now = Instant::now();
        let speaking: HashSet<String> = (self.heard.lock().unwrap().iter())
            .filter(|(_, heard)| now - **heard < RELEASE)
            .map(|(id, _)| id.clone())
            .collect();
        (speaking != self.current).then(|| {
            self.current = speaking.clone();
            speaking
        })
    }
}

impl Drop for Speaking {
    fn drop(&mut self) {
        self.taps.values().for_each(JoinHandle::abort);
    }
}

fn rms(samples: &[i16]) -> f64 {
    let sum: f64 = samples.iter().map(|&s| (s as f64 / 32768.0).powi(2)).sum();
    (sum / samples.len().max(1) as f64).sqrt()
}
