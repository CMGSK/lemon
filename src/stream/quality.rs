use gpui_kit::component::v_flex;
use gpui_kit::*;

use crate::settings::AppSettings;
use crate::stream::share_caps::{Block, Caps};
use lemon_components::card::section_label;
use lemon_components::choice::{Blocked, RadioGroup, Segmented};
use lemon_video::{Encoder, FrameRate, Resolution, StreamQuality};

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

    pub fn picker(self, shown: StreamQuality, caps: Caps, stretch: bool) -> AnyElement {
        match self {
            Self::Resolution => pick(self.id(), RESOLUTIONS, shown, caps, stretch, |q| {
                &mut q.resolution
            }),
            Self::FrameRate => pick(self.id(), FRAME_RATES, shown, caps, stretch, |q| {
                &mut q.frame_rate
            }),
            Self::Encoder => pick(self.id(), ENCODERS, shown, caps, stretch, |q| {
                &mut q.encoder
            }),
        }
    }

    pub fn radios(self, shown: StreamQuality, caps: Caps, cx: &App) -> Div {
        let group = match self {
            Self::Resolution => radios(self.id(), RESOLUTIONS, shown, caps, |q| &mut q.resolution),
            Self::FrameRate => radios(self.id(), FRAME_RATES, shown, caps, |q| &mut q.frame_rate),
            Self::Encoder => radios(self.id(), ENCODERS, shown, caps, |q| &mut q.encoder),
        };
        v_flex()
            .flex_1()
            .min_w_0()
            .gap(px(4.))
            .child(section_label(self.label(), cx).px(px(8.)))
            .child(group)
    }

    pub fn value(self, quality: StreamQuality) -> &'static str {
        fn find<T: PartialEq>(options: &[(T, &'static str)], value: T) -> &'static str {
            options
                .iter()
                .find(|(option, _)| *option == value)
                .map_or("", |(_, label)| label)
        }
        match self {
            Self::Resolution => find(RESOLUTIONS, quality.resolution),
            Self::FrameRate => find(FRAME_RATES, quality.frame_rate),
            Self::Encoder => find(ENCODERS, quality.encoder),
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

fn block<T: 'static>(
    shown: StreamQuality,
    caps: Caps,
    field: fn(&mut StreamQuality) -> &mut T,
) -> impl Fn(T) -> Option<Block> {
    move |value| {
        let mut candidate = shown;
        *field(&mut candidate) = value;
        caps.block(candidate)
    }
}

fn pick<T: Copy + PartialEq + 'static>(
    id: &'static str,
    options: &'static [(T, &'static str)],
    shown: StreamQuality,
    caps: Caps,
    stretch: bool,
    field: fn(&mut StreamQuality) -> &mut T,
) -> AnyElement {
    let block = block(shown, caps, field);
    let picker = Segmented::new(id, options.iter().copied(), *field(&mut { shown }))
        .blocked(move |value| block(value).map(Block::reason))
        .on_select(move |value, _, cx| {
            AppSettings::update(cx, |settings| *field(&mut settings.stream) = value);
        });
    match stretch {
        true => picker.full_width().into_any_element(),
        false => picker.into_any_element(),
    }
}

fn radios<T: Copy + PartialEq + 'static>(
    id: &'static str,
    options: &'static [(T, &'static str)],
    shown: StreamQuality,
    caps: Caps,
    field: fn(&mut StreamQuality) -> &mut T,
) -> AnyElement {
    let block = block(shown, caps, field);
    RadioGroup::new(id, options.iter().copied(), *field(&mut { shown }))
        .blocked(move |value| {
            block(value).map(|block| Blocked {
                tag: block.tag(),
                reason: block.reason(),
            })
        })
        .on_select(move |value, _, cx| {
            AppSettings::update(cx, |settings| *field(&mut settings.stream) = value);
        })
        .into_any_element()
}
