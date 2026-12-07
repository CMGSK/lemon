//! Holds the upload ready for the screen share's bitrate while its video is
//! published.
//!
//! WebRTC's bandwidth estimate only grows with what is sent, and a calm screen
//! sends little, so without this the estimate sinks to a few Mbps and a busy
//! screen then waits seconds for it to climb back, blurry meanwhile. Telling
//! WebRTC the share's bitrate keeps the estimate there without sending more.

use std::sync::Mutex;

/// Room left for the audio tracks and packet headers.
const AUDIO_HEADROOM: u64 = 1_000_000;

/// Counts reservations, so only the latest one lifts the limit when dropped.
static LATEST: Mutex<u64> = Mutex::new(0);

/// Holds the upload at a share's bitrate until dropped.
pub struct ShareUpload {
    reservation: u64,
}

impl ShareUpload {
    /// Reserves `bitrate`, the most the share's video sends. The limit is
    /// global and only one share is live at a time, so this replaces any
    /// reservation before it.
    pub fn reserve(bitrate: u64) -> Self {
        let mut latest = LATEST
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        *latest += 1;
        webrtc_sys::set_screen_share_bitrate(Some(bitrate + AUDIO_HEADROOM));
        Self {
            reservation: *latest,
        }
    }
}

impl Drop for ShareUpload {
    fn drop(&mut self) {
        let latest = LATEST
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        if *latest == self.reservation {
            webrtc_sys::set_screen_share_bitrate(None);
        }
    }
}
