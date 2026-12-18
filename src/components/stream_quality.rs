//! The pickers for how a screen share looks. A pick is saved in settings, so
//! it holds for every call and survives a restart; a running share follows.

use gpui_kit::*;

use crate::api::ShareLimits;
use crate::design::segmented::segmented;
use crate::settings::AppSettings;
use crate::voice::{Encoder, FrameRate, Resolution, StreamQuality};

const ABOVE_LIMIT: &str = "Above this server's limit";

#[derive(Clone, Copy)]
pub enum Knob {
    Resolution,
    FrameRate,
    Encoder,
}

impl Knob {
    pub const ALL: [Self; 3] = [Self::Resolution, Self::FrameRate, Self::Encoder];

    pub fn label(self) -> &'static str {
        match self {
            Self::Resolution => "Resolution",
            Self::FrameRate => "Frame rate",
            Self::Encoder => "Encoder",
        }
    }

    /// For Settings, where the server limit isn't known yet.
    pub fn description(self) -> &'static str {
        match self {
            Self::Resolution => {
                "Larger screens are scaled down. Calls lower it to what the server allows."
            }
            Self::FrameRate => "Higher is smoother and uses more bandwidth.",
            Self::Encoder => {
                "AV1 and VP9 look sharper for the same bandwidth. GPU encoding falls back to the CPU."
            }
        }
    }

    fn id(self) -> &'static str {
        match self {
            Self::Resolution => "stream-resolution",
            Self::FrameRate => "stream-frame-rate",
            Self::Encoder => "stream-encoder",
        }
    }

    /// Shows `shown` picked, dimming what `limits` rules out, if known.
    /// Stretched, it fills its parent's width.
    pub fn picker(
        self,
        shown: StreamQuality,
        limits: Option<ShareLimits>,
        stretch: bool,
        cx: &App,
    ) -> Div {
        match self {
            Self::Resolution => pick(self.id(), RESOLUTIONS, shown, limits, stretch, cx, |q| {
                &mut q.resolution
            }),
            Self::FrameRate => pick(self.id(), FRAME_RATES, shown, limits, stretch, cx, |q| {
                &mut q.frame_rate
            }),
            Self::Encoder => pick(self.id(), ENCODERS, shown, limits, stretch, cx, |q| {
                &mut q.encoder
            }),
        }
    }
}

const RESOLUTIONS: &[(Resolution, &str)] = &[
    (Resolution::P480, "480p"),
    (Resolution::P720, "720p"),
    (Resolution::P1080, "1080p"),
    (Resolution::P1440, "1440p"),
    (Resolution::Source, "Source"),
];

const FRAME_RATES: &[(FrameRate, &str)] = &[
    (FrameRate::Fps15, "15 fps"),
    (FrameRate::Fps30, "30 fps"),
    (FrameRate::Fps60, "60 fps"),
    (FrameRate::Fps120, "120 fps"),
];

const ENCODERS: &[(Encoder, &str)] = &[
    (Encoder::H264Gpu, "H264 GPU"),
    (Encoder::H264Cpu, "H264 CPU"),
    (Encoder::Vp9, "VP9"),
    (Encoder::Av1, "AV1"),
];

fn pick<T: Copy + PartialEq + 'static>(
    id: &'static str,
    options: &'static [(T, &'static str)],
    shown: StreamQuality,
    limits: Option<ShareLimits>,
    stretch: bool,
    cx: &App,
    field: fn(&mut StreamQuality) -> &mut T,
) -> Div {
    let picker =
        segmented(id, options.iter().copied(), *field(&mut { shown })).blocked(move |value| {
            let mut candidate = shown;
            *field(&mut candidate) = value;
            let fits = limits.is_none_or(|limits| candidate.fits(limits));
            (!fits).then_some(ABOVE_LIMIT)
        });
    let picker = if stretch { picker.stretch() } else { picker };
    picker.build(cx, move |value, _, cx| {
        AppSettings::update(cx, |settings| *field(&mut settings.stream) = value);
    })
}
