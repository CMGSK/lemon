//! Brief motions on chat rows: a message arriving at the bottom, a send
//! settling once the server takes it, a failed send showing why.
//!
//! Rows are virtualized and their element ids change when a send is
//! confirmed, so keyed element state can't carry these. The clocks live here,
//! with the channel, and rows sample them as they render.

use std::time::{Duration, Instant};

use gpui_kit::{App, Window};

use crate::design::motion;

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Motion {
    /// Rises a few pixels into place as it fades in.
    Arrive,
    /// The text firms from faint to full once the send lands.
    Settle,
    /// The reason a send failed fades in under it.
    Fail,
}

impl Motion {
    fn duration(self) -> Duration {
        match self {
            Self::Arrive | Self::Fail => motion::STANDARD,
            Self::Settle => motion::EXPRESSIVE,
        }
    }
}

/// How far along each motion a row is, 0 to 1. A row with no motion running
/// is at 1 in all of them.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Pose {
    pub arrive: f32,
    pub settle: f32,
    pub fail: f32,
}

impl Pose {
    pub const SETTLED: Self = Self {
        arrive: 1.,
        settle: 1.,
        fail: 1.,
    };
}

pub(super) struct RowMotions<K> {
    running: Vec<(K, Motion, Instant)>,
}

impl<K> Default for RowMotions<K> {
    fn default() -> Self {
        Self {
            running: Vec::new(),
        }
    }
}

impl<K: PartialEq> RowMotions<K> {
    /// Starts `motion` on the row `key`, dropping motions that have ended.
    pub fn start(&mut self, key: K, motion: Motion) {
        self.running
            .retain(|(_, motion, at)| at.elapsed() < motion.duration());
        self.running.push((key, motion, Instant::now()));
    }

    /// Carries a row's motions over when its key changes, as a send's does
    /// once the server names the message.
    pub fn rekey(&mut self, from: &K, to: K)
    where
        K: Clone,
    {
        for (key, _, _) in &mut self.running {
            if key == from {
                *key = to.clone();
            }
        }
    }

    /// The row's pose at this frame, asking for the next one while any
    /// motion on it still runs.
    pub fn pose(&self, key: &K, window: &mut Window, cx: &App) -> Pose {
        let mut pose = Pose::SETTLED;
        for (row, kind, at) in &self.running {
            if row != key {
                continue;
            }
            let amount = motion::since(*at, kind.duration(), window, cx);
            match kind {
                Motion::Arrive => pose.arrive = amount,
                Motion::Settle => pose.settle = amount,
                Motion::Fail => pose.fail = amount,
            }
        }
        pose
    }
}

#[cfg(test)]
mod tests {
    use super::{Motion, RowMotions};

    #[test]
    fn rekeying_carries_a_send_into_its_message() {
        let mut motions = RowMotions::default();
        motions.start("pending", Motion::Arrive);
        motions.rekey(&"pending", "sent");
        assert!(motions.running.iter().all(|(key, ..)| *key == "sent"));
    }

    #[test]
    fn starting_a_motion_drops_ended_ones() {
        let mut motions = RowMotions::default();
        motions.running.push((
            "old",
            Motion::Arrive,
            std::time::Instant::now() - std::time::Duration::from_secs(1),
        ));
        motions.start("new", Motion::Arrive);
        assert_eq!(motions.running.len(), 1);
        assert_eq!(motions.running[0].0, "new");
    }
}
