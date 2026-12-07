use crate::api::ShareLimits;
use livekit::options::{VideoCodec, VideoEncoderBackend};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ShareSettings {
    pub resolution: Resolution,
    pub frame_rate: FrameRate,
    pub encoder: Encoder,
    pub(crate) limits: ShareLimits,
}

impl ShareSettings {
    pub fn new(limits: ShareLimits) -> Self {
        Self {
            resolution: Resolution::P1080,
            frame_rate: FrameRate::Fps60,
            encoder: Encoder::H264Gpu,
            limits,
        }
        .with_limits(limits)
    }

    pub fn with_limits(mut self, limits: ShareLimits) -> Self {
        self.limits = limits;
        self.resolution = self.resolution.min(match limits.height {
            2160.. => Resolution::Source,
            1440.. => Resolution::P1440,
            1080.. => Resolution::P1080,
            _ => Resolution::P720,
        });
        self.frame_rate = self.frame_rate.min(match limits.fps {
            120.. => FrameRate::Fps120,
            60.. => FrameRate::Fps60,
            _ => FrameRate::Fps30,
        });
        self
    }

    pub fn allowed(&self) -> bool {
        self.with_limits(self.limits) == *self
    }
}

const BITRATE_1080P60: f64 = 12_000_000.0;
const MIN_BITRATE: f64 = 1_000_000.0;

impl ShareSettings {
    /// Bits per second for frames of this size.
    pub fn bitrate(&self, width: u32, height: u32) -> u64 {
        let pixels = f64::from(width) * f64::from(height) / (1920.0 * 1080.0);
        let rate = (f64::from(self.frame_rate.fps()) / 60.0).sqrt();
        ((BITRATE_1080P60 * pixels * rate).max(MIN_BITRATE) as u64).min(self.limits.bitrate)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Resolution {
    P480,
    P720,
    P1080,
    P1440,
    Source,
}

impl Resolution {
    pub const ALL: [Self; 5] = [
        Self::P480,
        Self::P720,
        Self::P1080,
        Self::P1440,
        Self::Source,
    ];

    /// Scales a captured frame down to fit, keeping its shape. Sizes are
    /// even, as the encoders keep a chroma sample per two pixels.
    pub fn fit(self, width: u32, height: u32) -> (u32, u32) {
        let (max_width, max_height) = match self {
            Self::P480 => (854, 480),
            Self::P720 => (1280, 720),
            Self::P1080 => (1920, 1080),
            Self::P1440 => (2560, 1440),
            Self::Source => {
                // Fluxer gives Source a 4K pixel budget regardless of aspect ratio.
                let scale = (3840.0 * 2160.0 / (f64::from(width) * f64::from(height)))
                    .sqrt()
                    .min(1.0);
                let even = |size| (((f64::from(size) * scale) as u32) & !1).max(2);
                return (even(width), even(height));
            }
        };
        let scale = (f64::from(max_width) / f64::from(width))
            .min(f64::from(max_height) / f64::from(height));
        if scale >= 1.0 {
            return ((width & !1).max(2), (height & !1).max(2));
        }
        let even = |size: f64| ((size / 2.0).round() as u32 * 2).max(2);
        (
            even(f64::from(width) * scale),
            even(f64::from(height) * scale),
        )
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum FrameRate {
    Fps15,
    Fps30,
    Fps60,
    Fps120,
}

impl FrameRate {
    pub const ALL: [Self; 4] = [Self::Fps15, Self::Fps30, Self::Fps60, Self::Fps120];

    pub fn fps(self) -> u32 {
        match self {
            Self::Fps15 => 15,
            Self::Fps30 => 30,
            Self::Fps60 => 60,
            Self::Fps120 => 120,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Encoder {
    /// Falls back to the CPU where the GPU cannot encode H264.
    H264Gpu,
    H264Cpu,
    /// On the GPU where it encodes VP9 (VA-API on Intel), else libvpx.
    Vp9,
    /// On the GPU where it encodes AV1 (VA-API, NVENC), else libaom.
    Av1,
}

impl Encoder {
    pub const ALL: [Self; 4] = [Self::H264Gpu, Self::H264Cpu, Self::Vp9, Self::Av1];

    pub(super) fn codec(self) -> VideoCodec {
        match self {
            Self::H264Gpu | Self::H264Cpu => VideoCodec::H264,
            Self::Vp9 => VideoCodec::VP9,
            Self::Av1 => VideoCodec::AV1,
        }
    }

    pub(super) fn backend(self) -> VideoEncoderBackend {
        match self {
            Self::H264Gpu | Self::Vp9 | Self::Av1 => VideoEncoderBackend::Hardware,
            Self::H264Cpu => VideoEncoderBackend::Software,
        }
    }
}

#[cfg(test)]
impl ShareSettings {
    /// A synthetic instance that permits the full benchmark matrix.
    pub(super) fn for_test_instance() -> Self {
        Self::new(ShareLimits {
            bitrate: 50_000_000,
            height: 2160,
            fps: 120,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn small_screens_keep_their_size() {
        assert_eq!(Resolution::P1080.fit(1920, 1080), (1920, 1080));
        assert_eq!(Resolution::P1080.fit(1366, 768), (1366, 768));
        assert_eq!(Resolution::Source.fit(3840, 2160), (3840, 2160));
        assert_eq!(Resolution::Source.fit(2160, 3840), (2160, 3840));
        assert_eq!(Resolution::Source.fit(7680, 4320), (3840, 2160));
    }

    #[test]
    fn odd_sizes_lose_a_pixel() {
        assert_eq!(Resolution::Source.fit(641, 361), (640, 360));
        assert_eq!(Resolution::P1080.fit(1365, 767), (1364, 766));
    }

    #[test]
    fn large_screens_fit_the_chosen_resolution() {
        assert_eq!(Resolution::P1080.fit(3840, 2160), (1920, 1080));
        assert_eq!(Resolution::P720.fit(2560, 1440), (1280, 720));
        assert_eq!(Resolution::P480.fit(1920, 1080), (854, 480));
        // Ultrawide is bound by width.
        assert_eq!(Resolution::P1080.fit(5120, 1440), (1920, 540));
        // Portrait is bound by height.
        assert_eq!(Resolution::P1080.fit(1440, 2560), (608, 1080));
    }

    #[test]
    fn bitrate_follows_size_and_frame_rate() {
        let at = |frame_rate| ShareSettings {
            frame_rate,
            ..ShareSettings::for_test_instance()
        };
        assert_eq!(at(FrameRate::Fps60).bitrate(1920, 1080), 12_000_000);
        assert!(at(FrameRate::Fps120).bitrate(1920, 1080) > 12_000_000);
        assert!(at(FrameRate::Fps30).bitrate(1280, 720) < 12_000_000);
        assert_eq!(at(FrameRate::Fps15).bitrate(640, 360), 1_000_000);
        assert_eq!(at(FrameRate::Fps120).bitrate(3840, 2160), 50_000_000);
    }

    #[test]
    fn a_downgrade_limits_capture_and_every_published_codec() {
        use super::super::share::video_options;
        let limits = ShareLimits {
            bitrate: 2_500_000,
            height: 1300,
            fps: 59,
        };
        for encoder in Encoder::ALL {
            let requested = ShareSettings {
                encoder,
                resolution: Resolution::Source,
                frame_rate: FrameRate::Fps120,
                ..ShareSettings::for_test_instance()
            };
            let settings = requested.with_limits(limits);
            assert!(settings.allowed());
            assert_eq!(settings.resolution, Resolution::P1080);
            assert_eq!(settings.frame_rate, FrameRate::Fps30);
            let (w, h) = settings.resolution.fit(3840, 2160);
            assert_eq!((w, h), (1920, 1080));
            let encoding = video_options(settings, w, h).video_encoding.unwrap();
            assert_eq!(encoding.max_bitrate, limits.bitrate);
            assert_eq!(encoding.max_framerate, 30.);
        }
    }
}
