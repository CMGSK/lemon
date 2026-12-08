mod highlights;
mod layout;
mod paint;
mod pill;

use std::ops::Range;
use std::sync::Arc;

use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use crate::components::link_color::link_color;
use crate::emoji::{self, Segment};
use crate::markup::{Rich, Span, SpanKind};
use highlights::{Styles, highlights, underline};
use layout::{EmojiLayout, SPACES, Sizing, TextMetrics, placeholder};
use paint::{Draw, Placed, paint};
use pill::PillColors;

/// Text with unicode emoji drawn as Fluxer draws them. Each emoji becomes
/// fixed-width spaces the text wraps and truncates around, with the emoji
/// painted over them.
#[derive(IntoElement)]
pub struct EmojiText {
    id: Option<ElementId>,
    rich: Rich,
    kind: Kind,
}

#[derive(Clone, Copy, PartialEq)]
enum Kind {
    /// Emoji from the color emoji font at the text size.
    Name,
    /// Larger emoji images, jumbo when the text is only emoji.
    Message,
    /// Larger emoji images, never jumbo.
    Prose,
}

impl EmojiText {
    /// Plain text such as channel and user names.
    pub fn new(text: impl Into<SharedString>) -> Self {
        Self {
            id: None,
            rich: Rich::plain(text),
            kind: Kind::Name,
        }
    }

    /// Message content, with its mentions as pills and links to click.
    pub fn message(id: impl Into<ElementId>, rich: Rich) -> Self {
        Self {
            id: Some(id.into()),
            rich,
            kind: Kind::Message,
        }
    }

    /// Formatted text such as an embed's, where emoji stay text-sized.
    pub fn rich(id: impl Into<ElementId>, rich: Rich) -> Self {
        Self {
            id: Some(id.into()),
            rich,
            kind: Kind::Prose,
        }
    }
}

impl RenderOnce for EmojiText {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let Rich {
            text: source,
            spans,
        } = self.rich;
        let images = self.kind != Kind::Name;
        let segments = match images {
            true => emoji::message_segments(&source),
            false => emoji::segments(&source),
        };
        let has_emoji = segments.iter().any(|s| matches!(s, Segment::Emoji(_)));
        if !has_emoji && spans.is_empty() {
            return source.into_any_element();
        }
        let sizing = match self.kind {
            Kind::Name => Sizing::Text,
            Kind::Message => Sizing::message(&segments),
            Kind::Prose => Sizing::Message,
        };
        let style = window.text_style();
        let font_size = style.font_size.to_pixels(window.rem_size());
        // Without emoji the text and its spans stand as they are.
        let (content, placed, layout, spans): (SharedString, _, _, Vec<Span>) = if !has_emoji {
            (source, Vec::new(), None, spans.to_vec())
        } else {
            let layout = EmojiLayout::new(sizing, &text_metrics(&style, font_size, window));
            let spaces = measure_spaces(&style, font_size, window);

            let mut text = String::with_capacity(source.len());
            let mut placed = Vec::new();
            let mut starts = Vec::with_capacity(segments.len() + 1);
            let mut index = 0;
            for segment in segments {
                // Where the segment starts in the source and in the text, and
                // whether spaces stand in for it.
                starts.push((index, text.len(), false));
                index += match segment {
                    Segment::Text(text) | Segment::Emoji(text) => text.len(),
                };
                let emoji = match segment {
                    Segment::Text(plain) => {
                        text.push_str(plain);
                        continue;
                    }
                    Segment::Emoji(emoji) => emoji,
                };
                let draw = match images {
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
                if let Some(segment) = starts.last_mut() {
                    segment.2 = true;
                }
                placed.push(Placed {
                    emoji: emoji.to_owned().into(),
                    draw,
                    start,
                    last: text.len() - last_space.len_utf8(),
                });
            }
            if placed.is_empty() && spans.is_empty() {
                return source.into_any_element();
            }
            // So a span that ends with the text's last emoji ends after it.
            starts.push((index, text.len(), false));

            // An offset inside an emoji the spaces stand in for, as where a
            // skin tone follows a bold base, moves past the spaces.
            let moved = |index: usize| {
                let segment = starts.partition_point(|&(source, _, _)| source <= index);
                let (source, start, replaced) = starts[segment.saturating_sub(1)];
                match replaced && index > source {
                    true => starts[segment].1,
                    false => start + (index - source),
                }
            };
            let spans = spans
                .iter()
                .map(|span| Span {
                    range: moved(span.range.start)..moved(span.range.end),
                    kind: span.kind.clone(),
                })
                .collect();
            (text.into(), placed, Some(layout), spans)
        };
        let pills: Vec<Range<usize>> = spans
            .iter()
            .filter(|span| span.kind == SpanKind::Mention)
            .map(|span| span.range.clone())
            .collect();
        let (links, urls): (Vec<Range<usize>>, Vec<SharedString>) = spans
            .iter()
            .filter_map(|span| match &span.kind {
                SpanKind::Link(url) => Some((span.range.clone(), url.clone())),
                _ => None,
            })
            .unzip();
        let colors = PillColors::new(cx);
        let link_color = link_color(cx);
        let styles = Styles {
            mention: HighlightStyle {
                color: Some(colors.text),
                font_weight: Some(FontWeight::MEDIUM),
                ..Default::default()
            },
            link: HighlightStyle {
                color: Some(link_color),
                ..Default::default()
            },
        };

        let id = self.id.filter(|_| !links.is_empty());
        let hovered = id.as_ref().map(|id| {
            let key = ElementId::NamedChild(Arc::new(id.clone()), "hovered-link".into());
            window.use_keyed_state(key, cx, |_, _| None::<usize>)
        });
        let mut highlights = highlights(&spans, &styles);
        if let Some(link) = hovered.as_ref().and_then(|hovered| *hovered.read(cx)) {
            // An edit can leave fewer links than the one last hovered.
            if let Some(link) = links.get(link) {
                underline(&mut highlights, link, link_color);
            }
        }

        let text = StyledText::new(content.clone()).with_highlights(highlights);
        let text_layout = text.layout().clone();
        let text = match id.zip(hovered) {
            // InteractiveText reports hovers only while the pointer is over
            // it, never the exit, so the wrapper tracks the link instead.
            Some((id, hovered)) => {
                let (ranges, layout, left) = (links.clone(), text_layout.clone(), hovered.clone());
                div()
                    .id(ElementId::NamedChild(Arc::new(id.clone()), "links".into()))
                    .on_mouse_move(move |event, _, cx| {
                        let link =
                            layout
                                .index_for_position(event.position)
                                .ok()
                                .and_then(|index| {
                                    ranges.iter().position(|range| range.contains(&index))
                                });
                        hover_link(&hovered, link, cx);
                    })
                    .on_hover(move |hovering, _, cx| {
                        if !hovering {
                            hover_link(&left, None, cx);
                        }
                    })
                    .child(
                        InteractiveText::new(id, text)
                            .on_click(links, move |index, _, cx| cx.open_url(&urls[index])),
                    )
                    .into_any_element()
            }
            None => text.into_any_element(),
        };
        div()
            .relative()
            .when_some(
                layout.filter(|_| sizing != Sizing::Text && !placed.is_empty()),
                |this, layout| {
                    this.line_height(px(layout.line_height))
                        .mt(px(-layout.lift))
                        .mb(px(layout.lift))
                },
            )
            .child(
                canvas(
                    |_, _, _| {},
                    move |_, (), window, cx| {
                        pill::paint(&text_layout, &content, &pills, colors, font_size, window);
                        if let Some(layout) = layout {
                            paint(&text_layout, &placed, layout, window, cx);
                        }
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

/// Underlines `link`, or none, re-rendering only on a change.
fn hover_link(hovered: &Entity<Option<usize>>, link: Option<usize>, cx: &mut App) {
    hovered.update(cx, |hovered, cx| {
        if *hovered != link {
            *hovered = link;
            cx.notify();
        }
    });
}
