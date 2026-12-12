//! Who is talking, measured directly on our local microphone PCM and each
//! remote participant's decoded Opus PCM.

use std::collections::{HashMap, HashSet};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

/// How long someone still counts as talking after going quiet.
const RELEASE: Duration = Duration::from_millis(220);
/// Senders suppress noise, so a remote mic is silent between words.
const REMOTE_LEVEL: f64 = 0.0003;
/// Our own mic idles around 0.0003 and speech reaches 0.006 and up.
const LOCAL_LEVEL: f64 = 0.003;

/// Keyed by voice connection id.
#[derive(Default, Clone)]
pub(super) struct Speaking {
    heard: Arc<Mutex<HashMap<String, Instant>>>,
    current: HashSet<String>,
}

impl Speaking {
    /// Notes decoded PCM from a remote participant's microphone.
    pub fn note_remote(&self, connection_id: &str, samples: &[i16]) {
        if rms(samples) >= REMOTE_LEVEL
            && let Ok(mut heard) = self.heard.lock()
        {
            heard.insert(connection_id.to_owned(), Instant::now());
        }
    }

    /// Notes the latest RMS level from our own PipeWire microphone capture.
    pub fn note_local_rms(&self, connection_id: &str, level: f64) {
        if level >= LOCAL_LEVEL
            && let Ok(mut heard) = self.heard.lock()
        {
            heard.insert(connection_id.to_owned(), Instant::now());
        }
    }

    pub fn forget(&self, connection_id: &str) {
        if let Ok(mut heard) = self.heard.lock() {
            heard.remove(connection_id);
        }
    }

    /// Who is talking now, if that changed.
    pub fn changed(&mut self) -> Option<HashSet<String>> {
        let now = Instant::now();
        let speaking: HashSet<String> = self
            .heard
            .lock()
            .unwrap()
            .iter()
            .filter(|(_, heard)| now - **heard < RELEASE)
            .map(|(id, _)| id.clone())
            .collect();
        (speaking != self.current).then(|| {
            self.current = speaking.clone();
            speaking
        })
    }
}

fn rms(samples: &[i16]) -> f64 {
    let sum: f64 = samples
        .iter()
        .map(|&s| (f64::from(s) / 32768.0).powi(2))
        .sum();
    (sum / samples.len().max(1) as f64).sqrt()
}
