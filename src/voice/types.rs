//! Core voice identifiers and video frame descriptors.

use std::fmt;
use std::os::fd::RawFd;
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

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct VideoResolution {
    pub width: u32,
    pub height: u32,
}

/// One plane of a zero-copy GPU DMA-BUF NV12 frame.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DmaBufPlane {
    pub fd: RawFd,
    pub offset: u32,
    pub pitch: u32,
    pub modifier: u64,
}

/// YUV-to-RGB color matrix of a video frame.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ColorMatrix {
    Bt601,
    Bt709,
}

/// Color space metadata of a decoded NV12 frame.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Colorimetry {
    pub matrix: ColorMatrix,
    pub full_range: bool,
}

impl Colorimetry {
    pub const BT601_LIMITED: Self = Self {
        matrix: ColorMatrix::Bt601,
        full_range: false,
    };

    pub const BT709_LIMITED: Self = Self {
        matrix: ColorMatrix::Bt709,
        full_range: false,
    };

    /// Standard WebRTC/ITU default when the bitstream omits colorimetry:
    /// BT.709 for HD (`>= 720p`) and BT.601 for SD.
    pub fn default_for_height(height: u32) -> Self {
        if height >= 720 {
            Self::BT709_LIMITED
        } else {
            Self::BT601_LIMITED
        }
    }

    /// Returns `[y_offset, y_scale, rv, gu, gv, bu]` with range scaling folded
    /// into the chroma coefficients for single-pass YUV→RGB conversion.
    pub fn yuv_to_rgb_coeffs(self) -> [f32; 6] {
        let (y_offset, y_scale, c_scale) = if self.full_range {
            (0.0, 1.0, 1.0)
        } else {
            (16.0 / 255.0, 255.0 / 219.0, 255.0 / 224.0)
        };
        let (rv, gu, gv, bu) = match self.matrix {
            ColorMatrix::Bt601 => (1.402, 0.344_136, 0.714_136, 1.772),
            ColorMatrix::Bt709 => (1.5748, 0.187_324, 0.468_124, 1.8556),
        };
        [
            y_offset,
            y_scale,
            rv * c_scale,
            gu * c_scale,
            gv * c_scale,
            bu * c_scale,
        ]
    }
}

/// Decoded NV12 frame living in GPU video memory as two DMA-BUF planes (Y and UV).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DmaBufFrame {
    pub width: i32,
    pub height: i32,
    pub planes: [DmaBufPlane; 2],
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
