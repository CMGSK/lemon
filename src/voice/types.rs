//! LiveKit participant and track identifiers.

use std::fmt;
use std::sync::Arc;

use livekit_protocol as proto;

macro_rules! string_newtype {
    ($(#[$meta:meta])* $vis:vis struct $name:ident) => {
        $(#[$meta])*
        #[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord)]
        $vis struct $name(pub Arc<str>);

        impl Default for $name {
            fn default() -> Self {
                Self(Arc::from(""))
            }
        }

        impl $name {
            pub fn as_str(&self) -> &str {
                &self.0
            }
        }

        impl fmt::Display for $name {
            fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                f.write_str(&self.0)
            }
        }

        impl AsRef<str> for $name {
            fn as_ref(&self) -> &str {
                &self.0
            }
        }

        impl From<String> for $name {
            fn from(value: String) -> Self {
                Self(Arc::from(value))
            }
        }

        impl From<&str> for $name {
            fn from(value: &str) -> Self {
                Self(Arc::from(value))
            }
        }
    };
}

string_newtype!(
    /// A LiveKit participant identity (e.g. `user_{user_id}_{connection_id}`).
    pub struct ParticipantIdentity
);

string_newtype!(
    /// A LiveKit track server ID (e.g. `TR_VC...`).
    pub struct TrackSid
);

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum TrackSource {
    Unknown,
    Camera,
    Microphone,
    Screenshare,
    ScreenshareAudio,
}

impl From<proto::TrackSource> for TrackSource {
    fn from(source: proto::TrackSource) -> Self {
        match source {
            proto::TrackSource::Camera => Self::Camera,
            proto::TrackSource::Microphone => Self::Microphone,
            proto::TrackSource::ScreenShare => Self::Screenshare,
            proto::TrackSource::ScreenShareAudio => Self::ScreenshareAudio,
            proto::TrackSource::Unknown => Self::Unknown,
        }
    }
}

impl From<TrackSource> for proto::TrackSource {
    fn from(source: TrackSource) -> Self {
        match source {
            TrackSource::Camera => Self::Camera,
            TrackSource::Microphone => Self::Microphone,
            TrackSource::Screenshare => Self::ScreenShare,
            TrackSource::ScreenshareAudio => Self::ScreenShareAudio,
            TrackSource::Unknown => Self::Unknown,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum TrackKind {
    Audio,
    Video,
}

impl From<proto::TrackType> for TrackKind {
    fn from(kind: proto::TrackType) -> Self {
        match kind {
            proto::TrackType::Video => Self::Video,
            proto::TrackType::Audio | proto::TrackType::Data => Self::Audio,
        }
    }
}

#[cfg(test)]
mod bench {
    use std::hint::black_box;
    use std::time::Instant;

    use super::TrackSid;

    /// Clones one track id 1,000,000 times.
    #[test]
    #[ignore]
    fn track_sid_benchmark() {
        let sid = TrackSid::from("TR_VC_0123456789ABCDEF");
        let t_sid = Instant::now();
        for _ in 0..1_000_000 {
            black_box(sid.clone());
        }
        let track_sid_1m_ms = t_sid.elapsed().as_secs_f64() * 1e3;
        println!("BENCH {{\"track_sid_1m_ms\":{track_sid_1m_ms:.3}}}");
    }
}
