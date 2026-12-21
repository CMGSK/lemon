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

pub fn parse(source: &str) -> Vec<Block> {
    block::parse(source)
}

#[derive(Clone, Debug, PartialEq)]
pub enum Block {
    Paragraph(Vec<Inline>),
    Blank(usize),
    Heading {
        level: u8,
        marker: Range<usize>,
        content: Vec<Inline>,
    },
    Subtext {
        marker: Range<usize>,
        content: Vec<Inline>,
    },
    Quote {
        markers: Vec<Range<usize>>,
        blocks: Vec<Block>,
    },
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
    pub ordinal: Option<u64>,
    pub blocks: Vec<Block>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct CodeBlock {
    pub language: Option<String>,
    pub text: String,
    pub fences: Vec<Range<usize>>,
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
    pub source: Range<usize>,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Inline {
    Text(Range<usize>),
    CustomEmoji {
        span: Range<usize>,
        id: Option<u64>,
        animated: bool,
    },
    Break(usize),
    Escape(Range<usize>),
    Format(Format),
    Code {
        span: Range<usize>,
        inner: Range<usize>,
        text: String,
    },
    Link {
        span: Range<usize>,
        label: Vec<Inline>,
        url: String,
    },
    AutoLink {
        span: Range<usize>,
        url: Range<usize>,
    },
    Mention(Range<usize>),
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
    ShortDateShortTime,
    ShortDateMediumTime,
    Relative,
}
