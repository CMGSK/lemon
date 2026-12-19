//! How loudly you talk while muted, so the mute button can tell you. The
//! level is measured on frames that are never sent and stays on this device.

mod detector;

use std::sync::Arc;
use std::sync::atomic::{AtomicU32, Ordering};
use std::time::Duration;

use gpui_kit::*;
use tokio::sync::Notify;

pub(super) use detector::MutedVoiceDetector;

/// About a display frame, so the cue moves smoothly while it shows.
const SAMPLE_EVERY: Duration = Duration::from_millis(16);

/// Written by mic capture, read by the UI. Rising from zero wakes the UI,
/// which then samples it until it falls back to zero.
#[derive(Clone, Default)]
pub(super) struct MutedVoice(Arc<Shared>);

#[derive(Default)]
struct Shared {
    level_bits: AtomicU32,
    rose: Notify,
}

impl MutedVoice {
    pub(super) fn set(&self, level: f32) {
        let before = f32::from_bits(self.0.level_bits.swap(level.to_bits(), Ordering::Relaxed));
        if before == 0. && level > 0. {
            self.0.rose.notify_one();
        }
    }

    pub(super) fn level(&self) -> f32 {
        f32::from_bits(self.0.level_bits.load(Ordering::Relaxed))
    }

    /// Copies the level into `into` at display rate while it is above zero,
    /// and parks while it is zero.
    pub(super) fn follow(self, into: WeakEntity<MutedVoiceLevel>, cx: &App) -> Task<()> {
        cx.spawn(async move |cx| {
            loop {
                self.0.rose.notified().await;
                loop {
                    let level = self.level();
                    if into.update(cx, |state, cx| state.set(level, cx)).is_err() {
                        return;
                    }
                    if level == 0. {
                        break;
                    }
                    cx.background_executor().timer(SAMPLE_EVERY).await;
                }
            }
        })
    }
}

/// How loudly you are talking while muted, 0 when you are not.
#[derive(Default)]
pub struct MutedVoiceLevel {
    level: f32,
}

impl MutedVoiceLevel {
    pub fn get(&self) -> f32 {
        self.level
    }

    pub(super) fn set(&mut self, level: f32, cx: &mut Context<Self>) {
        if self.level != level {
            self.level = level;
            cx.notify();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{MutedVoice, MutedVoiceLevel, SAMPLE_EVERY};
    use gpui_kit::{AppContext as _, TestAppContext};

    #[gpui_kit::test]
    fn the_buttons_follow_your_voice_and_settle_when_you_stop(cx: &mut TestAppContext) {
        let signal = MutedVoice::default();
        let level = cx.new(|_| MutedVoiceLevel::default());
        let _follow = cx.update(|cx| signal.clone().follow(level.downgrade(), cx));
        let shown = |cx: &mut TestAppContext| level.read_with(cx, |level, _| level.get());

        signal.set(0.6);
        cx.run_until_parked();
        assert_eq!(shown(cx), 0.6);

        signal.set(0.3);
        cx.executor().advance_clock(SAMPLE_EVERY);
        cx.run_until_parked();
        assert_eq!(shown(cx), 0.3);

        signal.set(0.);
        cx.executor().advance_clock(SAMPLE_EVERY);
        cx.run_until_parked();
        assert_eq!(shown(cx), 0.);
    }
}
