//! Each stream's volume lasts as long as the call, across rooms.

use std::collections::HashMap;

use livekit::prelude::ParticipantIdentity;

use super::playback::StreamAudio;

#[derive(Default)]
pub(super) struct StreamVolumes {
    streams: HashMap<ParticipantIdentity, StreamAudio>,
}

impl StreamVolumes {
    pub fn stream(&self, streamer: &ParticipantIdentity) -> StreamAudio {
        self.streams.get(streamer).copied().unwrap_or_default()
    }

    /// In percent. Changing the volume unmutes the stream. Returns whether
    /// anything changed.
    pub fn set_volume(&mut self, streamer: &ParticipantIdentity, volume: u8) -> bool {
        let audio = self.streams.entry(streamer.clone()).or_default();
        let before = *audio;
        audio.volume = volume.min(100);
        audio.muted = false;
        *audio != before
    }

    pub fn toggle_mute(&mut self, streamer: &ParticipantIdentity) {
        let audio = self.streams.entry(streamer.clone()).or_default();
        audio.muted = !audio.muted;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn streamer(name: &str) -> ParticipantIdentity {
        ParticipantIdentity(name.to_owned())
    }

    #[test]
    fn each_stream_keeps_its_own_volume() {
        let mut volumes = StreamVolumes::default();
        volumes.set_volume(&streamer("a"), 30);
        volumes.toggle_mute(&streamer("b"));
        assert_eq!(volumes.stream(&streamer("a")).volume, 30);
        assert!(volumes.stream(&streamer("b")).muted);
        assert_eq!(volumes.stream(&streamer("c")), StreamAudio::default());
    }

    #[test]
    fn changing_the_volume_unmutes_the_stream() {
        let mut volumes = StreamVolumes::default();
        let a = streamer("a");
        volumes.toggle_mute(&a);
        assert!(volumes.set_volume(&a, 250));
        assert_eq!(
            volumes.stream(&a),
            StreamAudio {
                volume: 100,
                muted: false
            }
        );
        assert!(!volumes.set_volume(&a, 100));
    }
}
