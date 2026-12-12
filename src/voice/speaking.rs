//! Who is talking, measured directly on our local microphone PCM and each
//! remote participant's decoded Opus PCM using lock-free atomic timestamps.

use std::collections::{HashMap, HashSet};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, LazyLock, Mutex};
use std::time::{Duration, Instant};

/// How long someone still counts as talking after going quiet.
const RELEASE: Duration = Duration::from_millis(220);
/// Senders suppress noise, so a remote mic is silent between words.
const REMOTE_LEVEL: f64 = 0.0003;
/// Squared `i16`-scale energy threshold (`(REMOTE_LEVEL * 32768.0)^2`),
/// allowing an integer sum-of-squares loop that LLVM auto-vectorizes with SIMD
/// instead of a serial floating-point reduction.
const REMOTE_LEVEL_S16_SQ: f64 = (REMOTE_LEVEL * 32768.0) * (REMOTE_LEVEL * 32768.0);
/// Our own mic idles around 0.0003 and speech reaches 0.006 and up.
const LOCAL_LEVEL: f64 = 0.003;

static EPOCH: LazyLock<Instant> = LazyLock::new(Instant::now);

#[inline]
fn now_micros() -> u64 {
    // `+ 1` reserves `0` as "never heard".
    EPOCH.elapsed().as_micros() as u64 + 1
}

/// Lock-free handle held by a remote audio decoder task to mark its speaker
/// active without touching a mutex or allocating a `String`.
#[derive(Clone)]
pub(super) struct SpeakerHandle {
    last_heard_us: Arc<AtomicU64>,
}

impl SpeakerHandle {
    /// Notes decoded PCM from a remote participant's microphone.
    #[inline]
    pub fn note_remote(&self, samples: &[i16]) {
        if exceeds_remote_level(samples) {
            self.last_heard_us.store(now_micros(), Ordering::Relaxed);
        }
    }
}

/// Keyed by voice connection id.
#[derive(Default, Clone)]
pub(super) struct Speaking {
    heard: Arc<Mutex<HashMap<String, Arc<AtomicU64>>>>,
    current: HashSet<String>,
}

impl Speaking {
    /// Registers a speaker and returns a lock-free handle for its decoder task.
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

    /// Notes the latest RMS level from our own PipeWire microphone capture.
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

    /// Who is talking now, if that changed.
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
pub(super) fn exceeds_remote_level(samples: &[i16]) -> bool {
    if samples.is_empty() {
        return false;
    }
    // Integer addition is associative, so LLVM auto-vectorizes this with
    // SIMD multiply-accumulate (e.g. `vpmaddwd`) instead of scalar FP adds.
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
    fn speaker_handle_marks_active_without_allocating() {
        let mut speaking = Speaking::default();
        let handle = speaking.register("conn_1");
        assert!(speaking.changed().is_none());

        // Silent frame does not trigger.
        handle.note_remote(&[0i16; 960]);
        assert!(speaking.changed().is_none());

        // Speech-level frame triggers.
        handle.note_remote(&[1200i16; 960]);
        let active = speaking.changed().expect("speaker became active");
        assert!(active.contains("conn_1"));

        speaking.forget("conn_1");
        let after = speaking.changed().expect("speaker forgotten");
        assert!(after.is_empty());
    }
}
