//! How loud a call plays.

use super::audio_io::AudioEngine;
use super::rtc::room::{LiveKitRoom, RemotePublication};
use super::types::TrackSource;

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

/// Plays at the output volume, and a stream at its own on top. A silenced
/// stream's audio is paused on the server so it isn't downloaded.
pub(super) async fn apply(
    room: &LiveKitRoom,
    audio: Option<&AudioEngine>,
    publication: &RemotePublication,
    deafened: bool,
    output_volume: u8,
    stream: StreamAudio,
) {
    let mut volume = gain(output_volume);
    let enabled = if publication.source == TrackSource::ScreenshareAudio {
        let enabled = !deafened && !stream.muted;
        room.set_track_enabled(&publication.sid, enabled).await;
        volume *= gain(stream.volume);
        enabled
    } else {
        !deafened
    };
    if let Some(audio) = audio {
        audio.set_track_gain(&publication.sid, volume, enabled);
    }
}

/// Fluxer's curve, under which each step sounds about as loud as the last:
/// 100% plays audio as sent, and 200% four times as loud.
pub(super) fn gain(percent: u8) -> f64 {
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
