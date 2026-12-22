use std::collections::HashMap;

use crate::audio::playback::StreamAudio;
use crate::types::ParticipantIdentity;

#[derive(Default)]
pub struct StreamVolumes {
    streams: HashMap<ParticipantIdentity, StreamAudio>,
}

impl StreamVolumes {
    pub fn stream(&self, streamer: &ParticipantIdentity) -> StreamAudio {
        self.streams.get(streamer).copied().unwrap_or_default()
    }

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
        ParticipantIdentity::from(name)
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
