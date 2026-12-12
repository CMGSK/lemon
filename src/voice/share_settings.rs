use str0m::format::Codec;

use crate::api::ShareLimits;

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
    /// Bits per second for frames of this size, at most the server's limit.
    pub fn bitrate(&self, width: u32, height: u32) -> u64 {
        let pixels = f64::from(width) * f64::from(height) / (1920.0 * 1080.0);
        let rate = (f64::from(self.frame_rate.fps()) / 60.0).sqrt();
        ((BITRATE_1080P60 * pixels * rate * self.encoder.efficiency()).max(MIN_BITRATE) as u64)
            .min(self.limits.bitrate)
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
    /// On the GPU where it encodes AV1 (VA-API), else libaom.
    Av1,
}

impl Encoder {
    pub const ALL: [Self; 4] = [Self::H264Gpu, Self::H264Cpu, Self::Vp9, Self::Av1];

    pub(super) fn codec(self) -> Codec {
        match self {
            Self::H264Gpu | Self::H264Cpu => Codec::H264,
            Self::Vp9 => Codec::Vp9,
            Self::Av1 => Codec::Av1,
        }
    }

    /// The share of H264's bitrate this codec needs to look about as good.
    /// Rough figures for hardware encoders on screen content.
    fn efficiency(self) -> f64 {
        match self {
            Self::H264Gpu | Self::H264Cpu => 1.0,
            Self::Vp9 => 0.75,
            Self::Av1 => 0.65,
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
        assert_eq!(Resolution::P1080.fit(5120, 1440), (1920, 540));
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
    fn newer_codecs_need_fewer_bits_for_the_same_picture() {
        let with = |encoder| ShareSettings {
            encoder,
            ..ShareSettings::for_test_instance()
        };
        let h264 = with(Encoder::H264Gpu).bitrate(1920, 1080);
        let vp9 = with(Encoder::Vp9).bitrate(1920, 1080);
        let av1 = with(Encoder::Av1).bitrate(1920, 1080);
        assert!(av1 < vp9 && vp9 < h264);
        assert_eq!(with(Encoder::Av1).bitrate(3840, 2160), 31_200_000);
    }
}
