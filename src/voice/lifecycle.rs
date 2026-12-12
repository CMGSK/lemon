//! Local transmission permission is independent of signaling. A queued packet
//! must still belong to the same unmuted capture epoch when it reaches RTP.
use std::sync::{
    Arc,
    atomic::{AtomicU32, Ordering},
};
use tokio_util::sync::CancellationToken;

#[derive(Clone)]
pub struct MicrophoneGate(Arc<AtomicU32>);

impl MicrophoneGate {
    pub fn new(muted: bool) -> Self {
        Self(Arc::new(AtomicU32::new(u32::from(muted))))
    }

    pub fn epoch(&self) -> u32 {
        self.0.load(Ordering::Acquire)
    }
    pub fn muted(&self) -> bool {
        !self.epoch().is_multiple_of(2)
    }
    pub fn set_muted(&self, muted: bool) {
        let _ = self
            .0
            .try_update(Ordering::AcqRel, Ordering::Acquire, |old| {
                (old % 2 != u32::from(muted)).then(|| old.wrapping_add(1))
            });
    }
    pub fn invalidate(&self) {
        self.0.fetch_add(2, Ordering::AcqRel);
    }
}

#[derive(Clone)]
pub enum Transmission {
    Mic(MicrophoneGate, u32),
    Desktop(CancellationToken),
    Video(CancellationToken, bool),
}

impl Transmission {
    pub fn allowed(&self) -> bool {
        match self {
            Self::Mic(gate, epoch) => epoch.is_multiple_of(2) && gate.epoch() == *epoch,
            Self::Desktop(token) | Self::Video(token, _) => !token.is_cancelled(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn muted_join_and_queued_packets_fail_closed() {
        let gate = MicrophoneGate::new(true);
        assert!(!Transmission::Mic(gate.clone(), gate.epoch()).allowed());
        gate.set_muted(false);
        let queued = Transmission::Mic(gate.clone(), gate.epoch());
        assert!(queued.allowed());
        gate.set_muted(true);
        gate.set_muted(false);
        assert!(!queued.allowed());
    }
    #[test]
    fn cancelling_share_revokes_both_workers_before_network_cleanup() {
        let token = CancellationToken::new();
        let audio = Transmission::Desktop(token.child_token());
        let video = Transmission::Video(token.child_token(), true);
        token.cancel();
        assert!(!audio.allowed() && !video.allowed());
    }
}
