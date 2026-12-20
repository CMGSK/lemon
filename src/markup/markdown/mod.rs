//! Fluxer-flavoured markdown: what a message's source says, as a tree of
//! blocks and inline nodes. Every node keeps the byte ranges of its source,
//! so the composer can paint markers and the chat can render the content.
#![allow(
    clippy::single_range_in_vec_init,
    reason = "markers are lists of source ranges, often of one"
)]

mod angle;
mod block;
mod code;
mod inline;
mod lines;
mod list;
mod table;
#[cfg(test)]
mod tests;
mod text;

use std::ops::Range;

pub use inline::inline;

/// Parses a whole message.
pub fn parse(source: &str) -> Vec<Block> {
    block::parse(source)
}

#[derive(Clone, Debug, PartialEq)]
pub enum Block {
    Paragraph(Vec<Inline>),
    /// Blank lines between two blocks.
    Blank(usize),
    Heading {
        level: u8,
        marker: Range<usize>,
        content: Vec<Inline>,
    },
    /// `-# small print`.
    Subtext {
        marker: Range<usize>,
        content: Vec<Inline>,
    },
    Quote {
        markers: Vec<Range<usize>>,
        blocks: Vec<Block>,
    },
    /// `> [!NOTE]` and its kin.
    Alert {
        kind: AlertKind,
        markers: Vec<Range<usize>>,
        blocks: Vec<Block>,
    },
    List {
        ordered: bool,
        items: Vec<Item>,
    },
    Code(CodeBlock),
    /// `||` on a line of its own, through the next line holding `||`.
    Spoiler {
        markers: Vec<Range<usize>>,
        blocks: Vec<Block>,
    },
    Table(Table),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AlertKind {
    Note,
    Tip,
    Important,
    Warning,
    Caution,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Item {
    pub marker: Range<usize>,
    /// The number an ordered item shows.
    pub ordinal: Option<u64>,
    pub blocks: Vec<Block>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct CodeBlock {
    pub language: Option<String>,
    /// The code as written, one `\n` after each line.
    pub text: String,
    /// The fences, the opening one with its language.
    pub fences: Vec<Range<usize>>,
    /// The source lines the code came from.
    pub lines: Vec<Range<usize>>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Align {
    None,
    Left,
    Center,
    Right,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Table {
    pub header: Vec<Vec<Inline>>,
    pub align: Vec<Align>,
    pub rows: Vec<Vec<Vec<Inline>>>,
    /// The whole table's source.
    pub source: Range<usize>,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Inline {
    /// Text as written, never across a line break.
    Text(Range<usize>),
    CustomEmoji {
        span: Range<usize>,
        id: Option<u64>,
        animated: bool,
    },
    /// A line break inside a paragraph, at the given source offset.
    Break(usize),
    /// `\*`: the source, of which everything after the `\` shows.
    Escape(Range<usize>),
    Format(Format),
    Code {
        span: Range<usize>,
        inner: Range<usize>,
        /// The code with its backslash escapes resolved.
        text: String,
    },
    /// `[label](url)`.
    Link {
        span: Range<usize>,
        label: Vec<Inline>,
        url: String,
    },
    /// A bare URL or `<url>`.
    AutoLink {
        span: Range<usize>,
        url: Range<usize>,
    },
    /// `<@id>`, `<@!id>`, `<@&id>`, `<#id>`, `@everyone` or `@here`.
    Mention(Range<usize>),
    /// `<t:unix:style>`.
    Timestamp {
        span: Range<usize>,
        unix: i64,
        style: TimestampStyle,
    },
}

#[derive(Clone, Debug, PartialEq)]
pub struct Format {
    pub style: Style,
    pub span: Range<usize>,
    /// The span without its markers.
    pub inner: Range<usize>,
    pub children: Vec<Inline>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Style {
    Strong,
    Emphasis,
    Underline,
    Strike,
    Spoiler,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TimestampStyle {
    ShortTime,
    LongTime,
    ShortDate,
    LongDate,
    ShortDateTime,
    LongDateTime,
    /// `s`: numeric date with short time.
    ShortDateShortTime,
    /// `S`: numeric date with time to the second.
    ShortDateMediumTime,
    Relative,
}
