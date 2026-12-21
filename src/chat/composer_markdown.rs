//! The draft's markdown as the composer shows it while you type: markers
//! dimmed, the text between them styled the way it will read once sent, and
//! a quote's marker drawn as its bar.
//! The textarea has one font, so code gets a colour of its own instead of
//! mono.

use std::ops::Range;

use gpui_kit::component::input::TextDecoration;
use gpui_kit::{
    FontStyle, FontWeight, HighlightStyle, Hsla, StrikethroughStyle, UnderlineStyle, px,
    transparent_black,
};

use lemon_components::markup::link;
use lemon_components::markup::markdown::{self, Block, Format, Inline, Style};
use lemon_theme::tokens::Tokens;

/// What each part of the draft looks like.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Look {
    pub marker: HighlightStyle,
    pub muted: HighlightStyle,
    /// A quote's first `>`, drawn as the bar a sent quote has: its glyph
    /// hidden on a fill that runs the full line height, so the bars of
    /// quoted lines join up.
    pub quote: HighlightStyle,
    /// The rest of a quote's marker, out of sight.
    pub hidden: HighlightStyle,
    pub link: HighlightStyle,
    pub code: HighlightStyle,
    pub spoiler: HighlightStyle,
}

impl Look {
    pub fn new(t: &Tokens) -> Self {
        let color = |color: Hsla| HighlightStyle {
            color: Some(color),
            ..Default::default()
        };
        Self {
            marker: color(t.ink_faint),
            muted: color(t.ink_muted),
            quote: HighlightStyle {
                color: Some(transparent_black()),
                background_color: Some(t.ink_faint),
                ..Default::default()
            },
            hidden: color(transparent_black()),
            link: color(t.link),
            code: color(t.tint(25.).1),
            spoiler: HighlightStyle {
                background_color: Some(t.well),
                ..Default::default()
            },
        }
    }
}

/// The decorations for `source`: its links, then the styles of its
/// content, then its markers over them.
pub fn decorations(source: &str, look: &Look) -> Vec<TextDecoration> {
    let mut paint = Paint {
        source,
        look,
        content: Vec::new(),
        markers: Vec::new(),
    };
    if source.contains("://") || source.contains("www.") {
        for range in link::ranges(source) {
            paint.content.push(TextDecoration::new(range, look.link));
        }
    }
    paint.blocks(&markdown::parse(source));
    let mut out = paint.content;
    out.append(&mut paint.markers);
    out
}

struct Paint<'a> {
    source: &'a str,
    look: &'a Look,
    content: Vec<TextDecoration>,
    markers: Vec<TextDecoration>,
}

impl Paint<'_> {
    fn style(&mut self, range: Range<usize>, style: HighlightStyle) {
        if !range.is_empty() {
            self.content.push(TextDecoration::new(range, style));
        }
    }

    fn marker(&mut self, range: Range<usize>) {
        if !range.is_empty() {
            self.markers
                .push(TextDecoration::new(range, self.look.marker));
        }
    }

    /// From `start` to the end of its line.
    fn line_from(&self, start: usize) -> Range<usize> {
        let end = self.source[start..]
            .find('\n')
            .map_or(self.source.len(), |at| start + at);
        start..end
    }

    fn blocks(&mut self, blocks: &[Block]) {
        for block in blocks {
            self.block(block);
        }
    }

    fn block(&mut self, block: &Block) {
        match block {
            Block::Paragraph(content) => self.inlines(content),
            Block::Blank(_) => {}
            Block::Heading {
                marker, content, ..
            } => {
                self.marker(marker.clone());
                let bold = HighlightStyle {
                    font_weight: Some(FontWeight::BOLD),
                    ..Default::default()
                };
                self.style(self.line_from(marker.end), bold);
                self.inlines(content);
            }
            Block::Subtext { marker, content } => {
                self.marker(marker.clone());
                self.style(self.line_from(marker.end), self.look.muted);
                self.inlines(content);
            }
            Block::Quote { markers, blocks }
            | Block::Alert {
                markers, blocks, ..
            } => {
                for marker in markers {
                    let bar = marker.start..marker.start + 1;
                    self.markers
                        .push(TextDecoration::new(bar.clone(), self.look.quote));
                    self.markers
                        .push(TextDecoration::new(bar.end..marker.end, self.look.hidden));
                }
                self.blocks(blocks);
            }
            Block::List { items, .. } => {
                for item in items {
                    self.marker(item.marker.clone());
                    self.blocks(&item.blocks);
                }
            }
            Block::Code(code) => {
                for fence in &code.fences {
                    self.marker(fence.clone());
                }
                for line in &code.lines {
                    self.style(line.clone(), self.look.code);
                }
            }
            Block::Spoiler { markers, blocks } => {
                if let [open, close] = markers.as_slice() {
                    self.style(open.end..close.start, self.look.spoiler);
                }
                for marker in markers {
                    self.marker(marker.clone());
                }
                self.blocks(blocks);
            }
            Block::Table(table) => {
                for cell in table.header.iter().chain(table.rows.iter().flatten()) {
                    self.inlines(cell);
                }
            }
        }
    }

    fn inlines(&mut self, inlines: &[Inline]) {
        for inline in inlines {
            self.inline(inline);
        }
    }

    fn inline(&mut self, inline: &Inline) {
        match inline {
            Inline::Text(_)
            | Inline::Break(_)
            | Inline::Mention(_)
            | Inline::CustomEmoji { .. } => {}
            Inline::Escape(span) => self.marker(span.start..span.start + 1),
            Inline::Format(format) => self.format(format),
            Inline::Code { span, inner, .. } => {
                self.style(inner.clone(), self.look.code);
                self.marker(span.start..inner.start);
                self.marker(inner.end..span.end);
            }
            Inline::Link { span, label, .. } => {
                let label_end = self.source[span.clone()]
                    .rfind("](")
                    .map_or(span.end, |at| span.start + at);
                self.style(span.start + 1..label_end, self.look.link);
                self.inlines(label);
                self.marker(span.start..span.start + 1);
                self.marker(label_end..span.end);
            }
            Inline::AutoLink { span, url } => {
                self.style(url.clone(), self.look.link);
                self.marker(span.start..url.start);
                self.marker(url.end..span.end);
            }
            Inline::Timestamp { span, .. } => self.style(span.clone(), self.look.code),
        }
    }

    fn format(&mut self, format: &Format) {
        let style = match format.style {
            Style::Strong => HighlightStyle {
                font_weight: Some(FontWeight::BOLD),
                ..Default::default()
            },
            Style::Emphasis => HighlightStyle {
                font_style: Some(FontStyle::Italic),
                ..Default::default()
            },
            Style::Underline => HighlightStyle {
                underline: Some(UnderlineStyle {
                    thickness: px(1.),
                    ..Default::default()
                }),
                ..Default::default()
            },
            Style::Strike => HighlightStyle {
                strikethrough: Some(StrikethroughStyle {
                    thickness: px(1.),
                    ..Default::default()
                }),
                ..Default::default()
            },
            Style::Spoiler => self.look.spoiler,
        };
        self.style(format.inner.clone(), style);
        self.inlines(&format.children);
        self.marker(format.span.start..format.inner.start);
        self.marker(format.inner.end..format.span.end);
    }
}

#[cfg(test)]
mod tests {
    use gpui_kit::hsla;

    use super::*;

    fn look() -> Look {
        let color = |hue: f32| HighlightStyle {
            color: Some(hsla(hue, 1., 0.5, 1.)),
            ..Default::default()
        };
        Look {
            marker: color(0.1),
            muted: color(0.2),
            quote: color(0.6),
            hidden: color(0.7),
            link: color(0.3),
            code: color(0.4),
            spoiler: color(0.5),
        }
    }

    /// Each decoration as the text it covers and what it is.
    fn painted(source: &str) -> Vec<(&str, &'static str)> {
        let look = look();
        decorations(source, &look)
            .into_iter()
            .map(|decoration| {
                let style = decoration.style;
                let name = if style == look.marker {
                    "marker"
                } else if style == look.muted {
                    "muted"
                } else if style == look.quote {
                    "quote"
                } else if style == look.hidden {
                    "hidden"
                } else if style == look.link {
                    "link"
                } else if style == look.code {
                    "code"
                } else if style == look.spoiler {
                    "spoiler"
                } else if style.font_weight == Some(FontWeight::BOLD) {
                    "bold"
                } else if style.font_style == Some(FontStyle::Italic) {
                    "italic"
                } else if style.underline.is_some() {
                    "underline"
                } else if style.strikethrough.is_some() {
                    "strike"
                } else {
                    "other"
                };
                (&source[decoration.range], name)
            })
            .collect()
    }

    #[test]
    fn markers_dim_and_what_they_hold_takes_their_style() {
        assert_eq!(
            painted("**b *i*** ~~s~~"),
            [
                ("b *i*", "bold"),
                ("i", "italic"),
                ("s", "strike"),
                ("*", "marker"),
                ("*", "marker"),
                ("**", "marker"),
                ("**", "marker"),
                ("~~", "marker"),
                ("~~", "marker"),
            ]
        );
    }

    #[test]
    fn code_gets_its_colour_and_nothing_inside_it_is_read() {
        assert_eq!(
            painted("`**x**`"),
            [("**x**", "code"), ("`", "marker"), ("`", "marker")]
        );
        assert_eq!(
            painted("```rs\nlet a = 1;\n```"),
            [
                ("let a = 1;", "code"),
                ("```rs", "marker"),
                ("```", "marker")
            ]
        );
    }

    #[test]
    fn headings_bold_and_subtext_mutes() {
        assert_eq!(
            painted("## Title\n-# small"),
            [
                ("Title", "bold"),
                ("small", "muted"),
                ("## ", "marker"),
                ("-# ", "marker"),
            ]
        );
    }

    #[test]
    fn lists_and_escapes_dim_their_markers() {
        assert_eq!(
            painted("- item\n\\*kept"),
            [("- ", "marker"), ("\\", "marker")]
        );
    }

    #[test]
    fn a_quote_marker_becomes_a_bar() {
        assert_eq!(
            painted("> quoted\n> more"),
            [
                (">", "quote"),
                (" ", "hidden"),
                (">", "quote"),
                (" ", "hidden")
            ]
        );
        assert_eq!(painted(">>> all"), [(">", "quote"), (">> ", "hidden")]);
    }

    #[test]
    fn links_tint_their_label_and_dim_the_rest() {
        assert_eq!(
            painted("[docs](https://a.test)"),
            [
                ("[docs](https://a.test)", "link"),
                ("docs", "link"),
                ("[", "marker"),
                ("](https://a.test)", "marker"),
            ]
        );
    }

    #[test]
    fn spoilers_show_their_text_on_a_fill() {
        assert_eq!(
            painted("||secret||"),
            [("secret", "spoiler"), ("||", "marker"), ("||", "marker")]
        );
    }

    #[test]
    fn plain_text_and_mentions_go_undecorated() {
        assert!(painted("hi <@1> there").is_empty());
    }
}
