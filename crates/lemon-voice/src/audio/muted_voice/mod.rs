mod detector;

use std::sync::Arc;
use std::sync::atomic::{AtomicU32, Ordering};

use tokio::sync::Notify;

pub(crate) use detector::MutedVoiceDetector;

#[derive(Clone, Default)]
pub struct MutedVoice(Arc<Shared>);

#[derive(Default)]
struct Shared {
    level_bits: AtomicU32,
    rose: Notify,
}

impl MutedVoice {
    pub fn set(&self, level: f32) {
        let before = f32::from_bits(self.0.level_bits.swap(level.to_bits(), Ordering::Relaxed));
        if before == 0. && level > 0. {
            self.0.rose.notify_one();
        }
    }

    pub fn level(&self) -> f32 {
        f32::from_bits(self.0.level_bits.load(Ordering::Relaxed))
    }

    pub async fn rose(&self) {
        self.0.rose.notified().await;
    }
}

#[cfg(test)]
mod tests {
    use super::MutedVoice;

    #[tokio::test]
    async fn a_rise_from_silence_wakes_whoever_waits() {
        let signal = MutedVoice::default();
        signal.set(0.4);
        signal.rose().await;
        assert_eq!(signal.level(), 0.4);
    }
}
