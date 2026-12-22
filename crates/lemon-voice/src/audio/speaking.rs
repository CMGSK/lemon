use std::collections::{HashMap, HashSet};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, LazyLock, Mutex};
use std::time::{Duration, Instant};

const RELEASE: Duration = Duration::from_millis(220);
const REMOTE_LEVEL: f64 = 0.0003;
const REMOTE_LEVEL_S16_SQ: f64 = (REMOTE_LEVEL * 32768.0) * (REMOTE_LEVEL * 32768.0);
const LOCAL_LEVEL: f64 = 0.003;

static EPOCH: LazyLock<Instant> = LazyLock::new(Instant::now);

#[inline]
fn now_micros() -> u64 {
    EPOCH.elapsed().as_micros() as u64 + 1
}

#[derive(Clone)]
pub(crate) struct SpeakerHandle {
    last_heard_us: Arc<AtomicU64>,
}

impl SpeakerHandle {
    #[inline]
    pub fn note_remote(&self, samples: &[i16]) {
        if exceeds_remote_level(samples) {
            self.last_heard_us.store(now_micros(), Ordering::Relaxed);
        }
    }
}

#[derive(Default, Clone)]
pub(crate) struct Speaking {
    heard: Arc<Mutex<HashMap<String, Arc<AtomicU64>>>>,
    current: HashSet<String>,
}

impl Speaking {
    pub fn register(&self, connection_id: &str) -> SpeakerHandle {
        let mut heard = self.heard.lock().unwrap_or_else(|p| p.into_inner());
        let slot = heard
            .entry(connection_id.to_owned())
            .or_insert_with(|| Arc::new(AtomicU64::new(0)))
            .clone();
        SpeakerHandle {
            last_heard_us: slot,
        }
    }

    pub fn note_local_rms(&self, connection_id: &str, level: f64) {
        if level >= LOCAL_LEVEL {
            let ts = now_micros();
            if let Ok(mut heard) = self.heard.lock() {
                if let Some(slot) = heard.get(connection_id) {
                    slot.store(ts, Ordering::Relaxed);
                } else {
                    heard.insert(connection_id.to_owned(), Arc::new(AtomicU64::new(ts)));
                }
            }
        }
    }

    pub fn forget(&self, connection_id: &str) {
        if let Ok(mut heard) = self.heard.lock() {
            heard.remove(connection_id);
        }
    }

    pub fn changed(&mut self) -> Option<HashSet<String>> {
        let now = now_micros();
        let release_us = RELEASE.as_micros() as u64;
        let speaking: HashSet<String> = self
            .heard
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .iter()
            .filter(|(_, slot)| {
                let last = slot.load(Ordering::Relaxed);
                last != 0 && now.saturating_sub(last) < release_us
            })
            .map(|(id, _)| id.clone())
            .collect();
        (speaking != self.current).then(|| {
            self.current = speaking.clone();
            speaking
        })
    }
}

#[inline]
pub(crate) fn exceeds_remote_level(samples: &[i16]) -> bool {
    if samples.is_empty() {
        return false;
    }
    let sum_sq: u64 = samples
        .iter()
        .map(|&s| {
            let x = i64::from(s);
            (x * x) as u64
        })
        .sum();
    (sum_sq as f64) >= REMOTE_LEVEL_S16_SQ * samples.len() as f64
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_speaker_shows_while_loud_and_goes_when_forgotten() {
        let mut speaking = Speaking::default();
        let handle = speaking.register("conn_1");
        assert!(speaking.changed().is_none());

        handle.note_remote(&[0i16; 960]);
        assert!(speaking.changed().is_none());

        handle.note_remote(&[1200i16; 960]);
        let active = speaking.changed().expect("speaker became active");
        assert!(active.contains("conn_1"));

        speaking.forget("conn_1");
        let after = speaking.changed().expect("speaker forgotten");
        assert!(after.is_empty());
    }
}
