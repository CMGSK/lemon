//! Named resolution and frame rate pairs, so picking a stream's look is one
//! click on what it's for instead of two numbers.

use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use crate::components::share_caps::Caps;
use crate::design::surface::Tip as _;
use crate::design::tokens::{Radius, Tokens};
use crate::settings::AppSettings;
use crate::voice::{FrameRate, Resolution, StreamQuality};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Preset {
    Smooth,
    Balanced,
    Sharp,
    Max,
}

impl Preset {
    pub const ALL: [Self; 4] = [Self::Smooth, Self::Balanced, Self::Sharp, Self::Max];

    pub fn name(self) -> &'static str {
        match self {
            Self::Smooth => "Smooth",
            Self::Balanced => "Balanced",
            Self::Sharp => "Sharp",
            Self::Max => "Max",
        }
    }

    fn detail(self) -> &'static str {
        match self {
            Self::Smooth => "720p · 60 fps",
            Self::Balanced => "1080p · 60 fps",
            Self::Sharp => "Source · 30 fps",
            Self::Max => "Source · 120 fps",
        }
    }

    fn pair(self) -> (Resolution, FrameRate) {
        match self {
            Self::Smooth => (Resolution::P720, FrameRate::Fps60),
            Self::Balanced => (Resolution::P1080, FrameRate::Fps60),
            Self::Sharp => (Resolution::Source, FrameRate::Fps30),
            Self::Max => (Resolution::Source, FrameRate::Fps120),
        }
    }

    /// `quality` with this preset's resolution and frame rate.
    pub fn apply(self, quality: StreamQuality) -> StreamQuality {
        let (resolution, frame_rate) = self.pair();
        StreamQuality {
            resolution,
            frame_rate,
            ..quality
        }
    }

    /// The preset `quality` matches, or `None` for a custom pair.
    pub fn of(quality: StreamQuality) -> Option<Self> {
        Self::ALL
            .into_iter()
            .find(|preset| preset.pair() == (quality.resolution, quality.frame_rate))
    }
}

/// The presets as a row of pills, `shown` lit and what `caps` rules out
/// dimmed with its reason.
pub fn pills(shown: StreamQuality, caps: Caps, cx: &App) -> Div {
    let current = Preset::of(shown);
    let t = Tokens::get(cx);
    let (hover, accent, ink, muted, well) = (t.hover, t.accent, t.ink, t.ink_muted, t.well);
    let r = t.radius(Radius::Control);
    div()
        .flex()
        .gap(px(4.))
        .p(px(3.))
        .rounded(t.radius_around(Radius::Control, 3.))
        .bg(well)
        .shadow(vec![t.edge()])
        .children(Preset::ALL.map(|preset| {
            let block = caps.block(preset.apply(shown));
            div()
                .id(("stream-preset", preset as usize))
                .flex_1()
                .flex()
                .items_center()
                .justify_center()
                .h(px(26.))
                .rounded(r)
                .border_1()
                .text_size(px(12.5))
                .font_weight(FontWeight::MEDIUM)
                .child(preset.name())
                .map(|pill| match (current == Some(preset), block) {
                    (true, _) => pill
                        .bg(accent.opacity(0.18))
                        .border_color(accent.opacity(0.6))
                        .text_color(ink)
                        .tip(preset.detail()),
                    (false, None) => pill
                        .border_color(transparent_black())
                        .text_color(muted)
                        .cursor_pointer()
                        .hover(move |s| s.bg(hover).text_color(ink))
                        .tip(preset.detail())
                        .on_click(move |_, _, cx| {
                            AppSettings::update(cx, |s| s.stream = preset.apply(s.stream));
                        }),
                    (false, Some(block)) => pill
                        .border_color(transparent_black())
                        .text_color(muted)
                        .opacity(0.45)
                        .tip(block.reason()),
                })
        }))
}

#[cfg(test)]
mod tests {
    use super::Preset;
    use crate::voice::{FrameRate, Resolution, StreamQuality};

    #[test]
    fn a_preset_is_found_from_the_quality_it_sets() {
        for preset in Preset::ALL {
            let quality = preset.apply(StreamQuality::default());
            assert_eq!(Preset::of(quality), Some(preset));
        }
    }

    #[test]
    fn a_custom_pair_matches_no_preset() {
        let quality = StreamQuality {
            resolution: Resolution::P480,
            frame_rate: FrameRate::Fps15,
            ..StreamQuality::default()
        };
        assert_eq!(Preset::of(quality), None);
    }

    #[test]
    fn a_preset_leaves_the_encoder_alone() {
        let quality = StreamQuality::default();
        assert_eq!(Preset::Max.apply(quality).encoder, quality.encoder);
    }
}
