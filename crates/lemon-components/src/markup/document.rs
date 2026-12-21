//! Markdown as it reads: the parsed tree turned into styled text, with
//! mentions named, escapes resolved and timestamps written out.

use std::sync::Arc;

use gpui_kit::SharedString;
use jiff::Timestamp;
use jiff::tz::TimeZone;

use super::markdown::{self, Inline, Style};
pub use super::markdown::{AlertKind, Align};
use super::rich::{Rich, RichBuilder, SpanKind};
use super::timestamp;

/// A message or embed's text, block by block.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Document {
    pub blocks: Arc<[Block]>,
    /// How many spoilers it holds, inline and around blocks.
    pub spoilers: usize,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Block {
    Paragraph(Rich),
    /// Blank lines kept between two blocks.
    Gap(usize),
    Heading(u8, Rich),
    Subtext(Rich),
    Quote(Vec<Block>),
    Alert(AlertKind, Vec<Block>),
    List(Vec<Item>),
    Code {
        language: Option<SharedString>,
        text: SharedString,
    },
    /// A spoiler around whole blocks, numbered among the document's spoilers.
    Spoiler(usize, Vec<Block>),
    Table {
        header: Vec<Rich>,
        align: Vec<Align>,
        rows: Vec<Vec<Rich>>,
    },
}

#[derive(Clone, Debug, PartialEq)]
pub struct Item {
    /// `•`, or the item's number as `3.`.
    pub marker: SharedString,
    pub blocks: Vec<Block>,
}

/// What a mention tag reads as: its label and role color.
pub type Mentioned = (String, Option<u32>);

/// What the text's tags stand for when it is read.
pub struct Reader<'a> {
    /// Names a `<@id>`-like tag, or leaves it as written.
    pub mention: &'a dyn Fn(&str) -> Option<Mentioned>,
    pub custom_emoji: bool,
    pub now: Timestamp,
    pub zone: TimeZone,
}

impl Reader<'_> {
    /// A reader that names nobody, at the current time and place.
    pub fn local() -> Reader<'static> {
        Reader {
            mention: &|_| None,
            custom_emoji: false,
            now: Timestamp::now(),
            zone: TimeZone::system(),
        }
    }
}

impl Document {
    pub fn new(source: &str, reader: &Reader) -> Self {
        let mut convert = Convert {
            source,
            reader,
            spoilers: 0,
        };
        let blocks = convert.blocks(&markdown::parse(source));
        Self {
            blocks: blocks.into(),
            spoilers: convert.spoilers,
        }
    }

    /// The document as one run of text, as when the whole of it is a
    /// single paragraph.
    pub fn paragraph(&self) -> Option<&Rich> {
        match &*self.blocks {
            [Block::Paragraph(rich)] => Some(rich),
            _ => None,
        }
    }
}

/// One line's markdown, such as a field or bio, with no blocks.
pub fn inline(source: &str) -> Rich {
    inline_with(source, &Reader::local())
}

/// The same, read by `reader`.
pub fn inline_with(source: &str, reader: &Reader) -> Rich {
    let mut convert = Convert {
        source,
        reader,
        spoilers: 0,
    };
    convert.rich(&markdown::inline(source))
}

struct Convert<'a> {
    source: &'a str,
    reader: &'a Reader<'a>,
    spoilers: usize,
}

impl Convert<'_> {
    fn blocks(&mut self, blocks: &[markdown::Block]) -> Vec<Block> {
        blocks.iter().map(|block| self.block(block)).collect()
    }

    fn block(&mut self, block: &markdown::Block) -> Block {
        use markdown::Block as B;
        match block {
            B::Paragraph(content) => Block::Paragraph(self.rich(content)),
            B::Blank(count) => Block::Gap(*count),
            B::Heading { level, content, .. } => Block::Heading(*level, self.rich(content)),
            B::Subtext { content, .. } => Block::Subtext(self.rich(content)),
            B::Quote { blocks, .. } => Block::Quote(self.blocks(blocks)),
            B::Alert { kind, blocks, .. } => Block::Alert(*kind, self.blocks(blocks)),
            B::List { items, .. } => Block::List(
                items
                    .iter()
                    .map(|item| Item {
                        marker: match item.ordinal {
                            Some(number) => format!("{number}.").into(),
                            None => "•".into(),
                        },
                        blocks: self.blocks(&item.blocks),
                    })
                    .collect(),
            ),
            B::Code(code) => Block::Code {
                language: code.language.clone().map(Into::into),
                // Four spaces a tab, so indented code keeps its shape.
                text: code
                    .text
                    .strip_suffix('\n')
                    .unwrap_or(&code.text)
                    .replace('\t', "    ")
                    .into(),
            },
            B::Spoiler { blocks, .. } => {
                let index = self.next_spoiler();
                Block::Spoiler(index, self.blocks(blocks))
            }
            B::Table(table) => Block::Table {
                header: table.header.iter().map(|cell| self.rich(cell)).collect(),
                align: table.align.clone(),
                rows: table
                    .rows
                    .iter()
                    .map(|row| row.iter().map(|cell| self.rich(cell)).collect())
                    .collect(),
            },
        }
    }

    fn next_spoiler(&mut self) -> usize {
        self.spoilers += 1;
        self.spoilers - 1
    }

    fn rich(&mut self, nodes: &[Inline]) -> Rich {
        let mut out = RichBuilder::default();
        self.inlines(nodes, &mut out);
        out.finish()
    }

    fn inlines(&mut self, nodes: &[Inline], out: &mut RichBuilder) {
        for node in nodes {
            self.inline(node, out);
        }
    }

    fn inline(&mut self, node: &Inline, out: &mut RichBuilder) {
        let source = self.source;
        match node {
            Inline::Text(range) => out.push_str(&source[range.clone()]),
            Inline::CustomEmoji { span, id, animated } => {
                let start = out.len();
                out.push_str(&source[span.clone()]);
                if self.reader.custom_emoji {
                    out.span(
                        start,
                        SpanKind::CustomEmoji {
                            id: *id,
                            animated: *animated,
                        },
                    );
                }
            }
            Inline::Break(_) => out.push('\n'),
            Inline::Escape(range) => out.push_str(&source[range.start + 1..range.end]),
            Inline::Format(format) => {
                let kind = match format.style {
                    Style::Strong => SpanKind::Bold,
                    Style::Emphasis => SpanKind::Italic,
                    Style::Underline => SpanKind::Underline,
                    Style::Strike => SpanKind::Strike,
                    Style::Spoiler => SpanKind::Spoiler {
                        index: self.next_spoiler(),
                        shown: false,
                    },
                };
                let start = out.len();
                self.inlines(&format.children, out);
                out.span(start, kind);
            }
            Inline::Code { text, .. } => {
                let start = out.len();
                out.push_str(text);
                out.span(start, SpanKind::Code);
            }
            Inline::Link { label, url, .. } => {
                let start = out.len();
                self.inlines(label, out);
                out.span(start, SpanKind::Link(url.clone().into()));
            }
            Inline::AutoLink { url, .. } => {
                let url = &source[url.clone()];
                out.link(url, url);
            }
            Inline::Mention(range) => {
                let tag = &source[range.clone()];
                match (self.reader.mention)(tag) {
                    Some((label, color)) => {
                        let start = out.len();
                        out.push_str(&label);
                        out.span(start, SpanKind::Mention(color));
                    }
                    None => out.push_str(tag),
                }
            }
            Inline::Timestamp { span, unix, style } => {
                match timestamp::format(*unix, *style, self.reader.now, &self.reader.zone) {
                    Some(time) => {
                        let start = out.len();
                        out.push_str(&time);
                        out.span(start, SpanKind::Timestamp);
                    }
                    None => out.push_str(&source[span.clone()]),
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::markup::Span;

    fn read(source: &str) -> Document {
        let mention = |tag: &str| (tag == "<@1>").then(|| ("@ame".to_owned(), Some(0xff0000)));
        let reader = Reader {
            mention: &mention,
            custom_emoji: false,
            now: Timestamp::UNIX_EPOCH,
            zone: TimeZone::UTC,
        };
        Document::new(source, &reader)
    }

    fn spans(rich: &Rich) -> Vec<(&str, SpanKind)> {
        rich.spans
            .iter()
            .map(|Span { range, kind }| (&rich.text[range.clone()], kind.clone()))
            .collect()
    }

    fn paragraph(source: &str) -> Rich {
        read(source).paragraph().expect("one paragraph").clone()
    }

    #[test]
    fn markers_go_and_their_styles_stay() {
        let rich = paragraph("a **b *c*** __u__ ~~s~~ `x*y`");

        assert_eq!(rich.text.as_ref(), "a b c u s x*y");
        assert_eq!(
            spans(&rich),
            [
                ("b c", SpanKind::Bold),
                ("c", SpanKind::Italic),
                ("u", SpanKind::Underline),
                ("s", SpanKind::Strike),
                ("x*y", SpanKind::Code),
            ]
        );
    }

    #[test]
    fn mentions_read_as_names_even_in_bold() {
        let rich = paragraph("**hi <@1>** and <@2>");

        assert_eq!(rich.text.as_ref(), "hi @ame and <@2>");
        assert_eq!(
            spans(&rich),
            [
                ("hi @ame", SpanKind::Bold),
                ("@ame", SpanKind::Mention(Some(0xff0000))),
            ]
        );
    }

    #[test]
    fn escapes_drop_their_backslash() {
        assert_eq!(paragraph(r"\*not\* bold").text.as_ref(), "*not* bold");
    }

    #[test]
    fn links_keep_their_targets() {
        let rich = paragraph("[docs](https://a.test/d) and <https://b.test>");

        assert_eq!(rich.text.as_ref(), "docs and https://b.test");
        assert_eq!(
            spans(&rich),
            [
                ("docs", SpanKind::Link("https://a.test/d".into())),
                ("https://b.test", SpanKind::Link("https://b.test".into())),
            ]
        );
    }

    #[test]
    fn spoilers_are_numbered_in_order() {
        let document = read("||\nc\n||\n||a|| ||b||");

        let [Block::Spoiler(0, inner), Block::Paragraph(rich)] = &*document.blocks else {
            panic!("{document:?}");
        };
        assert_eq!(
            spans(rich),
            [
                (
                    "a",
                    SpanKind::Spoiler {
                        index: 1,
                        shown: false
                    }
                ),
                (
                    "b",
                    SpanKind::Spoiler {
                        index: 2,
                        shown: false
                    }
                ),
            ]
        );
        assert_eq!(inner, &[Block::Paragraph(Rich::plain("c"))]);
    }

    #[test]
    fn timestamps_read_as_times() {
        let rich = paragraph("at <t:3600:t>, <t:10:R>");

        assert_eq!(rich.text.as_ref(), "at 01:00, in a few seconds");
        assert_eq!(
            spans(&rich),
            [
                ("01:00", SpanKind::Timestamp),
                ("in a few seconds", SpanKind::Timestamp),
            ]
        );
    }

    #[test]
    fn blocks_keep_their_shape() {
        let document = read("# Title\n> quoted\n1. one\n2. two\n```rs\nfn x() {}\n```");

        assert_eq!(
            &*document.blocks,
            [
                Block::Heading(1, Rich::plain("Title")),
                Block::Quote(vec![Block::Paragraph(Rich::plain("quoted"))]),
                Block::List(vec![
                    Item {
                        marker: "1.".into(),
                        blocks: vec![Block::Paragraph(Rich::plain("one"))],
                    },
                    Item {
                        marker: "2.".into(),
                        blocks: vec![Block::Paragraph(Rich::plain("two"))],
                    },
                ]),
                Block::Code {
                    language: Some("rs".into()),
                    text: "fn x() {}".into(),
                },
            ]
        );
    }

    #[test]
    fn code_tabs_become_four_spaces() {
        let document = read("```\n\tx\n```");

        let [Block::Code { text, .. }] = &*document.blocks else {
            panic!("{document:?}");
        };
        assert_eq!(text.as_ref(), "    x");
    }

    #[test]
    fn line_breaks_stay_in_a_paragraph() {
        assert_eq!(paragraph("a\n*b*").text.as_ref(), "a\nb");
    }
}
