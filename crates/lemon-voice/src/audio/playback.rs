//! How loud a call plays.

use serde::{Deserialize, Serialize};

use crate::audio::io::AudioEngine;
use crate::rtc::room::RemotePublication;
use crate::types::TrackSource;

/// Per-user local playback level and mute, remembered across calls.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize, Serialize)]
#[serde(default)]
pub struct UserAudio {
    /// Percent, up to [`MAX_VOLUME`](Self::MAX_VOLUME).
    pub volume: u8,
    pub muted: bool,
}

impl UserAudio {
    pub const MAX_VOLUME: u8 = 200;

    pub fn is_default(self) -> bool {
        self == Self::default()
    }
}

impl Default for UserAudio {
    fn default() -> Self {
        Self {
            volume: 100,
            muted: false,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct StreamAudio {
    /// Percent, up to 100.
    pub volume: u8,
    pub muted: bool,
}

impl Default for StreamAudio {
    fn default() -> Self {
        Self {
            volume: 100,
            muted: false,
        }
    }
}

/// Updates the local mixer independently of the stream's server subscription.
pub(crate) fn apply(
    audio: &AudioEngine,
    publication: &RemotePublication,
    deafened: bool,
    output_volume: u8,
    stream: StreamAudio,
    user: UserAudio,
) {
    let (volume, muted) = if publication.source == TrackSource::ScreenshareAudio {
        (stream.volume, stream.muted)
    } else {
        (user.volume.min(UserAudio::MAX_VOLUME), user.muted)
    };
    audio.set_track_gain(
        &publication.sid,
        gain(output_volume) * gain(volume),
        !deafened && !muted,
    );
}

/// Fluxer's curve, under which each step sounds about as loud as the last:
/// 100% plays audio as sent, and 200% four times as loud.
pub(crate) fn gain(percent: u8) -> f64 {
    let above_full = (f64::from(percent) - 100.0) / 100.0;
    match percent {
        0 => 0.0,
        1..=100 => 10_f64.powf(above_full * 1.2),
        _ => 4_f64.powf(above_full),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn full_volume_plays_as_sent() {
        assert_eq!(gain(100), 1.0);
    }

    #[test]
    fn lower_volumes_play_quieter_down_to_silence() {
        let half = gain(50);
        assert!((0.2..0.3).contains(&half), "{half}");
        assert_eq!(gain(0), 0.0);
    }

    #[test]
    fn higher_volumes_boost() {
        assert_eq!(gain(150), 2.0);
        assert_eq!(gain(200), 4.0);
    }
}
