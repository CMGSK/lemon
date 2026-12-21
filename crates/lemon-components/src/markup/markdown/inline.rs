//! Inline markdown: emphasis and its kin, code, spoilers, links, mentions and
//! timestamps. A marker with no closer stays as written.

use std::ops::Range;

use super::angle::{self, Tag};
use super::lines::{self, Joined};
use super::text::{byte_at, can_close_single, can_open_single, left_flanking, run_end, visible};
use super::{Format, Inline, Style};
use crate::markup::link;

/// How far past its opener a closing marker may sit.
const REACH: usize = 4096;
/// How deep formatting nests before markers read as text.
const DEPTH: usize = 10;
/// What a backslash makes literal.
const ESCAPABLE: &[u8] = b"[]()\\*_~`@#-|:<>";

/// Parses `text` on its own; offsets count from its start.
pub fn inline(text: &str) -> Vec<Inline> {
    parse(&Joined::new(&lines::split(text)))
}

/// Parses joined lines; offsets point into their source.
pub fn parse(joined: &Joined) -> Vec<Inline> {
    let mut scanner = Scanner {
        text: &joined.text,
        joined,
        no_bracket_until: 0,
        angle: None,
    };
    scanner.nodes(0..joined.text.len(), None, 0)
}

#[derive(Clone, Copy, PartialEq)]
enum Marker {
    /// A run of backticks this long.
    Code(usize),
    /// `*` or `_`.
    Single,
    Double(Style),
    /// `***` or `___`: emphasis around strong.
    Triple,
}

impl Marker {
    fn len(self) -> usize {
        match self {
            Marker::Code(len) => len,
            Marker::Single => 1,
            Marker::Double(_) => 2,
            Marker::Triple => 3,
        }
    }
}

/// What the scanner found at a position.
enum Found {
    Node(Inline, usize),
    /// Text through this offset, as written.
    Plain(usize),
}

struct Scanner<'a> {
    text: &'a str,
    joined: &'a Joined,
    /// Up to here, no `[` has a `]` after it on its line.
    no_bracket_until: usize,
    /// The last `>` search: from where, and the first `>` it found.
    angle: Option<(usize, Option<usize>)>,
}

impl Scanner<'_> {
    fn nodes(
        &mut self,
        range: Range<usize>,
        active: Option<(u8, bool)>,
        depth: usize,
    ) -> Vec<Inline> {
        let mut out = Vec::new();
        let (start, end) = (range.start, range.end);
        let mut plain = start;
        let mut index = start;
        while index < end {
            let found = match self.text.as_bytes()[index] {
                b'\\' => self.escape(index, end),
                b'h' => self.bare_link(index, start, end),
                b'<' => self.angle(index, end),
                b':' => self.shortcode(index, end),
                b'@' => self.everyone(index, end),
                b'[' => self.masked(index, end, active, depth),
                b'_' if self.inside_word(index, start, end) => Some(Found::Plain(index + 1)),
                b'*' | b'_' | b'~' | b'|' | b'`' => self.format(index, start, end, active, depth),
                _ => None,
            };
            match found {
                Some(Found::Node(node, next)) => {
                    self.text_nodes(plain..index, &mut out);
                    out.push(node);
                    plain = next;
                    index = next;
                }
                Some(Found::Plain(next)) => index = next,
                None => index += self.text[index..].chars().next().map_or(1, char::len_utf8),
            }
        }
        self.text_nodes(plain..end, &mut out);
        out
    }

    fn source(&self, range: Range<usize>) -> Range<usize> {
        self.joined.range(range)
    }

    /// Text as nodes that never cross a line break.
    fn text_nodes(&self, range: Range<usize>, out: &mut Vec<Inline>) {
        let mut start = range.start;
        for (offset, _) in self.text[range.clone()].match_indices('\n') {
            let at = range.start + offset;
            if start < at {
                out.push(Inline::Text(self.source(start..at)));
            }
            out.push(Inline::Break(self.joined.source(at)));
            start = at + 1;
        }
        if start < range.end {
            out.push(Inline::Text(self.source(start..range.end)));
        }
    }

    fn previous_char(&self, index: usize, start: usize) -> Option<char> {
        (index > start)
            .then(|| self.text[start..index].chars().next_back())
            .flatten()
    }

    /// A `_` between letters of a word, as in `snake_case`.
    fn inside_word(&self, index: usize, start: usize, end: usize) -> bool {
        self.previous_char(index, start)
            .is_some_and(char::is_alphanumeric)
            && (index + 1 >= end || self.text.as_bytes()[index + 1] != b'_')
    }

    fn escape(&self, index: usize, end: usize) -> Option<Found> {
        let bytes = self.text.as_bytes();
        let next = *bytes.get(index + 1).filter(|_| index + 1 < end)?;
        if next == b'`' {
            let run = run_end(self.text, index + 1, b'`').min(end);
            if run - (index + 1) >= 3 {
                return Some(self.escaped(index..run));
            }
        }
        let after_word =
            index > 0 && (bytes[index - 1].is_ascii_alphanumeric() || bytes[index - 1] == b'.');
        (ESCAPABLE.contains(&next) || (next == b'.' && after_word))
            .then(|| self.escaped(index..index + 2))
    }

    fn escaped(&self, range: Range<usize>) -> Found {
        Found::Node(Inline::Escape(self.source(range.clone())), range.end)
    }

    fn bare_link(&self, index: usize, start: usize, end: usize) -> Option<Found> {
        let previous = self.previous_char(index, start);
        if previous.is_some_and(char::is_alphanumeric) {
            return None;
        }
        let len = link::bare(&self.text[index..end], previous)?;
        let span = self.source(index..index + len);
        Some(Found::Node(
            Inline::AutoLink {
                span: span.clone(),
                url: span,
            },
            index + len,
        ))
    }

    /// The first `>` at or after `from`, remembered so a run of lone `<`
    /// is read once.
    fn closing_angle(&mut self, from: usize) -> Option<usize> {
        if let Some((searched, found)) = self.angle
            && searched <= from
            && found.is_none_or(|found| found >= from)
        {
            return found;
        }
        let found = self.text[from..].find('>').map(|offset| from + offset);
        self.angle = Some((from, found));
        found
    }

    fn angle(&mut self, index: usize, end: usize) -> Option<Found> {
        let close = self.closing_angle(index).filter(|close| *close < end)?;
        let next = close + 1;
        let span = self.source(index..next);
        let node = match angle::read(&self.text[index..next])? {
            Tag::Emoji(id, animated) => Inline::CustomEmoji {
                span,
                id: Some(id),
                animated,
            },
            Tag::Timestamp(unix, style) => Inline::Timestamp { span, unix, style },
            Tag::Mention => Inline::Mention(span),
            Tag::Link(url) => Inline::AutoLink {
                span,
                url: self.source(index + url.start..index + url.end),
            },
        };
        Some(Found::Node(node, next))
    }

    fn shortcode(&self, index: usize, end: usize) -> Option<Found> {
        let before = &self.text[..index];
        if before.ends_with('<') || before.ends_with("<a") {
            return None;
        }
        let name = &self.text[index + 1..end];
        let length = name
            .bytes()
            .take(33)
            .take_while(|byte| byte.is_ascii_alphanumeric() || *byte == b'_')
            .count();
        if !(2..=32).contains(&length) || name.as_bytes().get(length) != Some(&b':') {
            return None;
        }
        let next = index + length + 2;
        Some(Found::Node(
            Inline::CustomEmoji {
                span: self.source(index..next),
                id: None,
                animated: false,
            },
            next,
        ))
    }

    fn everyone(&self, index: usize, end: usize) -> Option<Found> {
        let rest = &self.text[index..end];
        let len = ["@everyone", "@here"]
            .iter()
            .find(|keyword| rest.starts_with(*keyword))?
            .len();
        Some(Found::Node(
            Inline::Mention(self.source(index..index + len)),
            index + len,
        ))
    }

    fn masked(
        &mut self,
        index: usize,
        end: usize,
        active: Option<(u8, bool)>,
        depth: usize,
    ) -> Option<Found> {
        if index < self.no_bracket_until {
            return None;
        }
        let Some(masked) = link::masked(&self.text[index..end]) else {
            let line_end = self.text[index..]
                .find('\n')
                .map_or(self.text.len(), |offset| index + offset);
            if !self.text[index + 1..line_end].contains(']') {
                self.no_bracket_until = line_end;
            }
            return None;
        };
        let label = index + masked.label.start..index + masked.label.end;
        let url = self.text[index + masked.url.start..index + masked.url.end].to_owned();
        let next = index + masked.len;
        let label = self.nodes(label, active, depth + 1);
        Some(Found::Node(
            Inline::Link {
                span: self.source(index..next),
                label,
                url,
            },
            next,
        ))
    }

    fn marker(&self, index: usize, end: usize) -> Option<Marker> {
        let at = |offset: usize| {
            if index + offset < end {
                self.text.as_bytes()[index + offset]
            } else {
                0
            }
        };
        Some(match (at(0), at(1), at(2)) {
            (b'*', b'*', b'*') | (b'_', b'_', b'_') => Marker::Triple,
            (b'|', b'|', _) => Marker::Double(Style::Spoiler),
            (b'~', b'~', _) => Marker::Double(Style::Strike),
            (b'*', b'*', _) => Marker::Double(Style::Strong),
            (b'_', b'_', _) => Marker::Double(Style::Underline),
            (b'`', _, _) => Marker::Code(run_end(self.text, index, b'`').min(end) - index),
            (b'*' | b'_', _, _) => Marker::Single,
            _ => return None,
        })
    }

    fn format(
        &mut self,
        index: usize,
        start: usize,
        end: usize,
        active: Option<(u8, bool)>,
        depth: usize,
    ) -> Option<Found> {
        if end - index < 2 {
            return None;
        }
        let delimiter = self.text.as_bytes()[index];
        let marker = self.marker(index, end)?;
        let len = marker.len();
        if active == Some((delimiter, len >= 2)) || depth >= DEPTH {
            return None;
        }
        if marker == Marker::Single {
            let previous = if index > start {
                self.text.as_bytes()[index - 1]
            } else {
                0
            };
            let next = if index + 1 < end {
                self.text.as_bytes()[index + 1]
            } else {
                0
            };
            if !can_open_single(delimiter, previous, next) {
                return None;
            }
        }
        let (inner_end, next) = self.closer(index, marker, end)?;
        let inner = index + len..inner_end;
        if next - index > REACH || !visible(&self.text[inner.clone()]) {
            return None;
        }
        let span = self.source(index..next);
        let node = match marker {
            Marker::Code(_) => Inline::Code {
                span,
                inner: self.source(inner.clone()),
                text: unescape_code(&self.text[inner]),
            },
            Marker::Triple => {
                let children = self.nodes(inner.clone(), Some((b'*', true)), depth + 1);
                let inner = self.source(inner);
                let strong = Format {
                    style: Style::Strong,
                    span: self.source(index + 1..next - 1),
                    inner: inner.clone(),
                    children,
                };
                Inline::Format(Format {
                    style: Style::Emphasis,
                    span,
                    inner,
                    children: vec![Inline::Format(strong)],
                })
            }
            Marker::Single | Marker::Double(_) => {
                let style = match marker {
                    Marker::Double(style) => style,
                    _ => Style::Emphasis,
                };
                let children = self.nodes(inner.clone(), Some((delimiter, len >= 2)), depth + 1);
                Inline::Format(Format {
                    style,
                    span,
                    inner: self.source(inner),
                    children,
                })
            }
        };
        Some(Found::Node(node, next))
    }

    /// Where the marker opened at `opener` closes: the end of its content,
    /// and the end of the closing marker.
    fn closer(&self, opener: usize, marker: Marker, end: usize) -> Option<(usize, usize)> {
        let len = marker.len();
        if end - opener < len * 2 {
            return None;
        }
        let mut position = opener + len;
        if let Marker::Code(len) = marker
            && len > 1
        {
            return self.code_end(position, len, end);
        }
        let bytes = self.text.as_bytes();
        let delimiter = bytes[opener];
        if marker == Marker::Double(Style::Spoiler)
            && self.text[position..end].starts_with("||")
            && position + 2 < end
        {
            position += 1;
        }
        let repeats = |at: usize, count: usize| {
            at + count <= end && bytes[at..at + count].iter().all(|byte| *byte == delimiter)
        };
        let mut nested = 0usize;
        while position < end && position - opener <= REACH {
            let byte = bytes[position];
            if matches!(marker, Marker::Code(_)) && matches!(byte, b'\n' | b'\r') {
                return None;
            }
            if byte == b'\\' && position + 1 < end {
                position += 2;
                continue;
            }
            match marker {
                Marker::Code(_) if byte == b'`' => {
                    if repeats(position, 2) {
                        position = run_end(self.text, position, b'`').min(end);
                        continue;
                    }
                    return Some((position, position + 1));
                }
                Marker::Single if byte == delimiter => {
                    if delimiter == b'*'
                        && let Some(skip) = self.nested_strong(position, end)
                    {
                        position = skip;
                        continue;
                    }
                    if delimiter == b'_' && repeats(position, 2) {
                        position += 2;
                        continue;
                    }
                    if can_close_single(
                        delimiter,
                        bytes[position - 1],
                        byte_at(&self.text[..end], position + 1),
                    ) {
                        return Some((position, position + 1));
                    }
                }
                Marker::Triple if repeats(position, 3) => {
                    if nested == 0 {
                        return Some((position, position + 3));
                    }
                    nested -= 1;
                    position += 3;
                    continue;
                }
                Marker::Triple if repeats(position, 2) => nested += 1,
                // `**` and `__` close with the last two of a longer run, so
                // emphasis inside can close just before them.
                Marker::Double(Style::Strong | Style::Underline) if repeats(position, 2) => {
                    let run = run_end(self.text, position, delimiter).min(end);
                    return Some((run - 2, run));
                }
                Marker::Double(_) if repeats(position, 2) => return Some((position, position + 2)),
                _ => {}
            }
            position += 1;
        }
        None
    }

    /// A `**` inside single emphasis that opens strong of its own: where
    /// that strong ends, so its markers don't close the emphasis.
    fn nested_strong(&self, position: usize, end: usize) -> Option<usize> {
        let run = run_end(self.text, position, b'*').min(end) - position;
        if run < 2 {
            return None;
        }
        let previous = self.text.as_bytes()[position - 1];
        let next = byte_at(&self.text[..end], position + run);
        if !left_flanking(previous, next) {
            return None;
        }
        let marker = self.marker(position, end)?;
        self.closer(position, marker, end).map(|(_, next)| next)
    }

    /// The end of a code span opened by `len` backticks: the first later
    /// run at least as long closes it with its last `len` backticks.
    fn code_end(&self, from: usize, len: usize, end: usize) -> Option<(usize, usize)> {
        let bytes = self.text.as_bytes();
        let mut position = from;
        while position < end && position - from <= REACH {
            match bytes[position] {
                b'\n' | b'\r' => return None,
                b'`' => {
                    let run = run_end(self.text, position, b'`').min(end);
                    if run - position >= len {
                        return Some((run - len, run));
                    }
                    position = run;
                }
                _ => position += 1,
            }
        }
        None
    }
}

/// Code with `\`` read as a backtick: half the backslashes before a
/// backtick stay.
fn unescape_code(code: &str) -> String {
    if !code.contains("\\`") {
        return code.to_owned();
    }
    let mut out = String::with_capacity(code.len());
    let mut rest = code;
    while let Some(slash) = rest.find('\\') {
        out.push_str(&rest[..slash]);
        let run = rest[slash..].len() - rest[slash..].trim_start_matches('\\').len();
        let after = &rest[slash + run..];
        if let Some(tail) = after.strip_prefix('`') {
            out.extend(std::iter::repeat_n('\\', run / 2));
            out.push('`');
            rest = tail;
        } else {
            out.extend(std::iter::repeat_n('\\', run));
            rest = after;
        }
    }
    out.push_str(rest);
    out
}
