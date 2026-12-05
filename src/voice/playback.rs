//! How loud the watched stream's audio plays, apart from everyone's mic.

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

impl StreamAudio {
    /// A curve under which each step sounds about as loud as the last.
    fn gain(self) -> f64 {
        let volume = f64::from(self.volume.min(100));
        if volume == 0.0 {
            return 0.0;
        }
        10_f64.powf((volume - 100.0) / 100.0 * 1.2)
    }

    /// Takes effect once the publication is subscribed, so it is applied
    /// again on each subscription. A muted stream's audio is not sent to us.
    pub(super) fn apply(self, publication: &RemoteTrackPublication) {
        if publication.source() != TrackSource::ScreenshareAudio {
            return;
        }
        let Some(RemoteTrack::Audio(track)) = publication.track() else {
            return;
        };
        publication.set_enabled(!self.muted);
        if !self.muted {
            webrtc_sys::set_audio_track_volume(&track.rtc_track().id(), self.gain());
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at(volume: u8) -> f64 {
        StreamAudio {
            volume,
            muted: false,
        }
        .gain()
    }

    #[test]
    fn full_volume_plays_as_sent() {
        assert_eq!(at(100), 1.0);
    }

    #[test]
    fn lower_volumes_play_quieter_down_to_silence() {
        let half = at(50);
        assert!((0.2..0.3).contains(&half), "{half}");
        assert_eq!(at(0), 0.0);
    }
}
