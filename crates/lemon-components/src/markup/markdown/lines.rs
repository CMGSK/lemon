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

    pub fn skip(&self, bytes: usize) -> Line<'a> {
        let bytes = bytes.min(self.text.len());
        Line {
            start: self.start + bytes,
            text: &self.text[bytes..],
        }
    }

    pub fn trim_start(&self) -> Line<'a> {
        let trimmed = self.text.trim_start_matches([' ', '\t']);
        self.skip(self.text.len() - trimmed.len())
    }

    pub fn trim_end(&self) -> Line<'a> {
        Line {
            start: self.start,
            text: self.text.trim_end(),
        }
    }

    pub fn indent(&self) -> usize {
        self.text.len() - self.text.trim_start_matches(' ').len()
    }

    pub fn is_blank(&self) -> bool {
        self.text.trim().is_empty()
    }
}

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

pub struct Joined {
    pub text: String,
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
