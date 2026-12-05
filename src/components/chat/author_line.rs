use gpui_kit::component::{ActiveTheme as _, h_flex};
use gpui_kit::*;

use crate::components::emoji_text::EmojiText;

/// `--message-line-height`, 1.375rem.
const LINE_HEIGHT: Rems = Rems(1.375);
const NAME_SIZE: Rems = Rems(1.);
/// `--message-timestamp-font-size`.
const TIME_SIZE: Rems = Rems(0.75);

/// A message group's author and time, sharing a baseline as Fluxer's
/// `align-items: baseline` puts them.
#[derive(IntoElement)]
pub struct AuthorLine {
    name: SharedString,
    time: SharedString,
}

impl AuthorLine {
    pub fn new(name: SharedString, time: SharedString) -> Self {
        Self { name, time }
    }
}

impl RenderOnce for AuthorLine {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        // gpui gives flex no text baselines, so `items_baseline` would line up
        // the boxes' bottoms; the time moves down to the name's baseline.
        let rem = window.rem_size();
        let line_height = LINE_HEIGHT.to_pixels(rem);
        let shift = baseline(
            FontWeight::MEDIUM,
            NAME_SIZE.to_pixels(rem),
            line_height,
            window,
        ) - baseline(
            FontWeight::NORMAL,
            TIME_SIZE.to_pixels(rem),
            line_height,
            window,
        );
        h_flex()
            .items_start()
            .gap_2()
            .line_height(line_height)
            .child(
                div()
                    .text_size(NAME_SIZE)
                    .font_weight(FontWeight::MEDIUM)
                    .child(EmojiText::new(self.name)),
            )
            .child(
                div()
                    .relative()
                    .top(shift)
                    .text_size(TIME_SIZE)
                    .text_color(cx.theme().muted_foreground)
                    .child(self.time),
            )
    }
}

/// How far below the top of a `line_height` line the text's baseline sits.
fn baseline(weight: FontWeight, size: Pixels, line_height: Pixels, window: &Window) -> Pixels {
    let font = Font {
        weight,
        ..window.text_style().font()
    };
    let text_system = window.text_system();
    let font = text_system.resolve_font(&font);
    // `descent` is negative: below the baseline.
    let (ascent, descent) = (
        text_system.ascent(font, size),
        -text_system.descent(font, size),
    );
    (line_height - ascent - descent) / 2. + ascent
}
