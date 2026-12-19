//! The pickers for how a screen share looks. A pick is saved in settings, so
//! it holds for every call and survives a restart; a running share follows.

use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use crate::components::share_caps::{Block, Caps};
use crate::design::segmented::segmented;
use crate::design::surface::Tip as _;
use crate::design::tokens::{Radius, Tokens};
use crate::settings::AppSettings;
use crate::voice::{Encoder, FrameRate, Resolution, StreamQuality};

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

    /// Shows `shown` picked, dimming what `caps` rules out.
    /// Stretched, it fills its parent's width.
    pub fn picker(self, shown: StreamQuality, caps: Caps, stretch: bool, cx: &App) -> Div {
        match self {
            Self::Resolution => pick(self.id(), RESOLUTIONS, shown, caps, stretch, cx, |q| {
                &mut q.resolution
            }),
            Self::FrameRate => pick(self.id(), FRAME_RATES, shown, caps, stretch, cx, |q| {
                &mut q.frame_rate
            }),
            Self::Encoder => pick(self.id(), ENCODERS, shown, caps, stretch, cx, |q| {
                &mut q.encoder
            }),
        }
    }

    /// The options as a titled column of radio rows, `shown` picked and what
    /// `caps` rules out dimmed with its reason.
    pub fn radios(self, shown: StreamQuality, caps: Caps, cx: &App) -> Div {
        let rows = match self {
            Self::Resolution => radios(self.id(), RESOLUTIONS, shown, caps, cx, |q| {
                &mut q.resolution
            }),
            Self::FrameRate => radios(self.id(), FRAME_RATES, shown, caps, cx, |q| {
                &mut q.frame_rate
            }),
            Self::Encoder => radios(self.id(), ENCODERS, shown, caps, cx, |q| &mut q.encoder),
        };
        let t = Tokens::get(cx);
        div()
            .flex()
            .flex_col()
            .flex_1()
            .min_w_0()
            .gap(px(2.))
            .child(
                div()
                    .px(px(8.))
                    .pb(px(4.))
                    .text_size(px(11.))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(t.ink_faint)
                    .child(self.label().to_uppercase()),
            )
            .children(rows)
    }

    /// How `quality` reads for this knob, as its picker names it.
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

fn pick<T: Copy + PartialEq + 'static>(
    id: &'static str,
    options: &'static [(T, &'static str)],
    shown: StreamQuality,
    caps: Caps,
    stretch: bool,
    cx: &App,
    field: fn(&mut StreamQuality) -> &mut T,
) -> Div {
    let picker =
        segmented(id, options.iter().copied(), *field(&mut { shown })).blocked(move |value| {
            let mut candidate = shown;
            *field(&mut candidate) = value;
            caps.block(candidate).map(Block::reason)
        });
    let picker = if stretch { picker.stretch() } else { picker };
    picker.build(cx, move |value, _, cx| {
        AppSettings::update(cx, |settings| *field(&mut settings.stream) = value);
    })
}

fn radios<T: Copy + PartialEq + 'static>(
    id: &'static str,
    options: &'static [(T, &'static str)],
    shown: StreamQuality,
    caps: Caps,
    cx: &App,
    field: fn(&mut StreamQuality) -> &mut T,
) -> Vec<Stateful<Div>> {
    let t = Tokens::get(cx);
    let (hover, accent, ring, ink, muted, well) =
        (t.hover, t.accent, t.ink_faint, t.ink, t.ink_muted, t.well);
    let (control, chip) = (t.radius(Radius::Control), t.radius(Radius::Chip));
    let picked = *field(&mut { shown });
    options
        .iter()
        .enumerate()
        .map(move |(index, &(value, label))| {
            let mut candidate = shown;
            *field(&mut candidate) = value;
            let block = caps.block(candidate);
            let selected = value == picked;
            let dot = div()
                .flex()
                .flex_none()
                .items_center()
                .justify_center()
                .size(px(14.))
                .rounded_full()
                .border_1()
                .border_color(if selected { accent } else { ring })
                .when(selected, |dot| {
                    dot.child(div().size(px(6.)).rounded_full().bg(accent))
                });
            div()
                .id((id, index))
                .flex()
                .items_center()
                .gap(px(8.))
                .h(px(28.))
                .px(px(8.))
                .rounded(control)
                .text_size(px(13.))
                .text_color(if selected { ink } else { muted })
                .child(dot)
                .child(div().flex_1().min_w_0().truncate().child(label))
                .map(|row| match block {
                    Some(block) => row.opacity(0.5).tip(block.reason()).child(
                        div()
                            .px(px(5.))
                            .rounded(chip)
                            .bg(well)
                            .text_size(px(10.5))
                            .text_color(muted)
                            .child(block.tag()),
                    ),
                    None => row
                        .cursor_pointer()
                        .hover(move |s| s.bg(hover).text_color(ink))
                        .on_click(move |_, _, cx| {
                            AppSettings::update(cx, |settings| {
                                *field(&mut settings.stream) = value
                            });
                        }),
                })
        })
        .collect()
}
