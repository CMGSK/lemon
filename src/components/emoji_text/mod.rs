mod layout;
mod paint;
mod pill;

use std::ops::Range;
use std::sync::Arc;

use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use crate::emoji::{self, Segment};
use layout::{EmojiLayout, SPACES, Sizing, TextMetrics, placeholder};
use paint::{Draw, Placed, paint};
use pill::PillColors;

/// Text with unicode emoji drawn as Fluxer draws them. Each emoji becomes
/// fixed-width spaces the text wraps and truncates around, with the emoji
/// painted over them.
#[derive(IntoElement)]
pub struct EmojiText {
    text: SharedString,
    message: bool,
    mentions: Arc<[Range<usize>]>,
}

impl EmojiText {
    /// Plain text such as channel and user names, where emoji come from the
    /// color emoji font at the text size.
    pub fn new(text: impl Into<SharedString>) -> Self {
        Self {
            text: text.into(),
            message: false,
            mentions: Arc::default(),
        }
    }

    /// Message content, where emoji are larger images, and jumbo ones when
    /// the message is only emoji.
    pub fn message(text: impl Into<SharedString>) -> Self {
        Self {
            text: text.into(),
            message: true,
            mentions: Arc::default(),
        }
    }

    /// Byte ranges of the text to draw as mention pills.
    pub fn mentions(mut self, mentions: Arc<[Range<usize>]>) -> Self {
        self.mentions = mentions;
        self
    }
}

impl RenderOnce for EmojiText {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let segments = match self.message {
            true => emoji::message_segments(&self.text),
            false => emoji::segments(&self.text),
        };
        let has_emoji = segments.iter().any(|s| matches!(s, Segment::Emoji(_)));
        if !has_emoji && self.mentions.is_empty() {
            return self.text.into_any_element();
        }
        let sizing = match self.message {
            true => Sizing::message(&segments),
            false => Sizing::Text,
        };
        let style = window.text_style();
        let font_size = style.font_size.to_pixels(window.rem_size());
        let layout = EmojiLayout::new(sizing, &text_metrics(&style, font_size, window));
        let spaces = measure_spaces(&style, font_size, window);

        let mut text = String::with_capacity(self.text.len());
        let mut placed = Vec::new();
        let mut starts = Vec::with_capacity(segments.len());
        let mut source = 0;
        for segment in segments {
            starts.push((source, text.len()));
            source += match segment {
                Segment::Text(text) | Segment::Emoji(text) => text.len(),
            };
            let emoji = match segment {
                Segment::Text(plain) => {
                    text.push_str(plain);
                    continue;
                }
                Segment::Emoji(emoji) => emoji,
            };
            let draw = match self.message {
                true => Draw::Image,
                false => match emoji::metrics(emoji, cx) {
                    Some(metrics) => Draw::Glyph(metrics),
                    None => {
                        text.push_str(emoji);
                        continue;
                    }
                },
            };
            let width = match draw {
                Draw::Glyph(metrics) => metrics.advance * layout.size,
                Draw::Image => layout.size,
            };
            let spacer = placeholder(width, &spaces);
            let Some(last_space) = spacer.chars().next_back() else {
                text.push_str(emoji);
                continue;
            };
            let start = text.len();
            text.push_str(&spacer);
            placed.push(Placed {
                emoji: emoji.to_owned().into(),
                draw,
                start,
                last: text.len() - last_space.len_utf8(),
            });
        }
        if placed.is_empty() && self.mentions.is_empty() {
            return self.text.into_any_element();
        }

        let moved = |index: usize| {
            let segment = starts.partition_point(|&(source, _)| source <= index);
            let (source, start) = starts[segment.saturating_sub(1)];
            start + (index - source)
        };
        let pills: Vec<Range<usize>> = self
            .mentions
            .iter()
            .map(|range| moved(range.start)..moved(range.end))
            .collect();
        let colors = PillColors::new(cx);
        let label = HighlightStyle {
            color: Some(colors.text),
            font_weight: Some(FontWeight::MEDIUM),
            ..Default::default()
        };

        let content = SharedString::from(text);
        let text = StyledText::new(content.clone())
            .with_highlights(pills.iter().map(|pill| (pill.clone(), label)));
        let text_layout = text.layout().clone();
        div()
            .relative()
            .when(sizing != Sizing::Text && !placed.is_empty(), |this| {
                this.line_height(px(layout.line_height))
                    .mt(px(-layout.lift))
                    .mb(px(layout.lift))
            })
            .child(
                canvas(
                    |_, _, _| {},
                    move |_, (), window, cx| {
                        pill::paint(&text_layout, &content, &pills, colors, font_size, window);
                        paint(&text_layout, &placed, layout, window, cx);
                    },
                )
                .absolute()
                .top_0()
                .left_0()
                .size_full(),
            )
            .child(text)
            .into_any_element()
    }
}

fn text_metrics(style: &TextStyle, font_size: Pixels, window: &Window) -> TextMetrics {
    let text_system = window.text_system();
    let font = text_system.resolve_font(&style.font());
    TextMetrics {
        font_size: font_size.as_f32(),
        line_height: window.line_height().as_f32(),
        ascent: text_system.ascent(font, font_size).as_f32(),
        descent: -text_system.descent(font, font_size).as_f32(),
        rem: window.rem_size().as_f32(),
    }
}

/// The spaces' widths as the text will shape them, widest first.
fn measure_spaces(style: &TextStyle, font_size: Pixels, window: &Window) -> Vec<(char, f32)> {
    SPACES
        .into_iter()
        .map(|space| {
            let run = style.to_run(space.len_utf8());
            let line =
                window
                    .text_system()
                    .shape_line(space.to_string().into(), font_size, &[run], None);
            (space, line.width.as_f32())
        })
        .collect()
}
