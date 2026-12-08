//! How loud a call plays.

use livekit::prelude::*;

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

/// Plays at the output volume, and a stream at its own on top. Takes effect
/// once the publication is subscribed, so it is applied again on each
/// subscription. A silenced stream's audio is not sent to us.
pub(super) fn apply(
    publication: &RemoteTrackPublication,
    deafened: bool,
    output_volume: u8,
    stream: StreamAudio,
) {
    let Some(RemoteTrack::Audio(track)) = publication.track() else {
        return;
    };
    let mut volume = gain(output_volume);
    if publication.source() == TrackSource::ScreenshareAudio {
        // It skips the server when the track is already as asked, so nothing
        // else may turn the track on or off.
        publication.set_enabled(!deafened && !stream.muted);
        volume *= gain(stream.volume);
    } else if deafened {
        track.disable();
    } else {
        track.enable();
    }
    webrtc_sys::set_audio_track_volume(&track.rtc_track().id(), volume);
}

/// Fluxer's curve, under which each step sounds about as loud as the last:
/// 100% plays audio as sent, and 200% four times as loud.
fn gain(percent: u8) -> f64 {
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
