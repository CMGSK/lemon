//! Lines of the source that remember where they sit in it, so a quote's
//! content keeps the offsets of the message it came from.

use std::ops::Range;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Line<'a> {
    pub start: usize,
    pub text: &'a str,
}

impl<'a> Line<'a> {
    pub fn end(&self) -> usize {
        self.start + self.text.len()
    }

    pub fn range(&self) -> Range<usize> {
        self.start..self.end()
    }

    /// The line without its first `bytes`.
    pub fn skip(&self, bytes: usize) -> Line<'a> {
        let bytes = bytes.min(self.text.len());
        Line {
            start: self.start + bytes,
            text: &self.text[bytes..],
        }
    }

    /// The line without its leading spaces and tabs.
    pub fn trim_start(&self) -> Line<'a> {
        let trimmed = self.text.trim_start_matches([' ', '\t']);
        self.skip(self.text.len() - trimmed.len())
    }

    /// The line without trailing whitespace.
    pub fn trim_end(&self) -> Line<'a> {
        Line {
            start: self.start,
            text: self.text.trim_end(),
        }
    }

    /// How many spaces the line starts with.
    pub fn indent(&self) -> usize {
        self.text.len() - self.text.trim_start_matches(' ').len()
    }

    pub fn is_blank(&self) -> bool {
        self.text.trim().is_empty()
    }
}

/// `source` split at line breaks; a `\r` before a break is left out.
pub fn split(source: &str) -> Vec<Line<'_>> {
    let mut lines = Vec::new();
    let mut start = 0;
    for text in source.split('\n') {
        lines.push(Line {
            start,
            text: text.strip_suffix('\r').unwrap_or(text),
        });
        start += text.len() + 1;
    }
    lines
}

/// Lines joined with `\n` into one text, which can point back at the source.
pub struct Joined {
    pub text: String,
    /// Where each line starts: in `text`, and in the source.
    starts: Vec<(usize, usize)>,
}

impl Joined {
    pub fn new(lines: &[Line]) -> Self {
        let mut text = String::new();
        let mut starts = Vec::with_capacity(lines.len());
        for (index, line) in lines.iter().enumerate() {
            if index > 0 {
                text.push('\n');
            }
            starts.push((text.len(), line.start));
            text.push_str(line.text);
        }
        Self { text, starts }
    }

    /// The source offset of `offset` in the joined text.
    pub fn source(&self, offset: usize) -> usize {
        let line = self.starts.partition_point(|(joined, _)| *joined <= offset);
        match line.checked_sub(1).map(|line| self.starts[line]) {
            Some((joined, source)) => source + offset - joined,
            None => offset,
        }
    }

    pub fn range(&self, range: Range<usize>) -> Range<usize> {
        self.source(range.start)..self.source(range.end)
    }
}
