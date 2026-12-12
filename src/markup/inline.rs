//! The markdown embed descriptions are written in: quotes, bold, italics,
//! links and escapes.

use super::link;
use super::rich::{Rich, RichBuilder, SpanKind};

#[derive(Clone, Debug, PartialEq)]
pub enum Block {
    Paragraph(Rich),
    Quote(Rich),
}

pub fn blocks(markdown: &str) -> Vec<Block> {
    let mut blocks = Vec::new();
    let mut lines: Vec<&str> = Vec::new();
    let mut quoting = false;
    for line in markdown.lines() {
        let quoted = quote_line(line);
        if quoted.is_some() != quoting && !lines.is_empty() {
            push_block(&mut blocks, &lines, quoting);
            lines.clear();
        }
        quoting = quoted.is_some();
        lines.push(quoted.unwrap_or(line));
    }
    push_block(&mut blocks, &lines, quoting);
    blocks
}

pub fn inline(markdown: &str) -> Rich {
    let mut out = RichBuilder::default();
    parse(markdown, &mut out, true);
    out.finish()
}

fn quote_line(line: &str) -> Option<&str> {
    line.strip_prefix("> ")
        .or_else(|| (line == ">").then_some(""))
}

fn push_block(blocks: &mut Vec<Block>, lines: &[&str], quote: bool) {
    // Bots hold an empty line open with a lone variation selector.
    let blank = |line: &&str| {
        line.chars()
            .all(|c| c.is_whitespace() || ('\u{FE00}'..='\u{FE0F}').contains(&c))
    };
    let Some(first) = lines.iter().position(|line| !blank(line)) else {
        return;
    };
    let last = lines.iter().rposition(|line| !blank(line)).unwrap_or(first);
    let text = lines[first..=last]
        .iter()
        .map(|line| if blank(line) { "" } else { line })
        .collect::<Vec<_>>()
        .join("\n");
    let rich = inline(&text);
    blocks.push(match quote {
        true => Block::Quote(rich),
        false => Block::Paragraph(rich),
    });
}

/// Per-slice high-water marks that prevent quadratic/cubic backtracking when
/// a delimiter (`*`, `**`, `_`, `[`) has no matching closer anywhere in the
/// remaining text.
#[derive(Default)]
struct NoClose {
    star: bool,
    bold: bool,
    underscore: bool,
    /// Byte offset up to which `[` is known to have no closing `]` on the same line.
    bracket_until: usize,
}

fn parse(src: &str, out: &mut RichBuilder, links: bool) {
    let mut index = 0;
    let mut previous: Option<char> = None;
    let mut no_close = NoClose::default();
    while let Some(c) = src[index..].chars().next() {
        let rest = &src[index..];
        let word_start = !previous.is_some_and(char::is_alphanumeric);
        let consumed = match c {
            '\\' => match rest[1..].chars().next() {
                Some(escaped) if escaped.is_ascii_punctuation() => {
                    out.push(escaped);
                    1 + escaped.len_utf8()
                }
                _ => 0,
            },
            '*' if rest.starts_with("**") => {
                if no_close.bold {
                    0
                } else {
                    emphasis(rest, "**", SpanKind::Bold, out, links, &mut no_close.bold)
                }
            }
            '*' => {
                if no_close.star {
                    0
                } else {
                    emphasis(rest, "*", SpanKind::Italic, out, links, &mut no_close.star)
                }
            }
            '_' if word_start && !rest.starts_with("__") => {
                if no_close.underscore {
                    0
                } else {
                    underscore(rest, out, links, &mut no_close.underscore)
                }
            }
            '[' if links => {
                if index < no_close.bracket_until {
                    0
                } else {
                    match link::masked(rest) {
                        Some(masked) => {
                            let start = out.len();
                            parse(&rest[masked.label.clone()], out, false);
                            out.span(start, SpanKind::Link(rest[masked.url].to_owned().into()));
                            masked.len
                        }
                        None => {
                            // If there is no `]` before the next newline, no later `[`
                            // on this line can form a masked link either.
                            let line_end = rest.find('\n').unwrap_or(rest.len());
                            if !rest[1..line_end].contains(']') {
                                no_close.bracket_until = index + line_end;
                            }
                            0
                        }
                    }
                }
            }
            '<' if links => match link::angle(rest) {
                Some((url, len)) => {
                    out.link(&rest[url.clone()], &rest[url]);
                    len
                }
                None => 0,
            },
            'h' if links && word_start => match link::bare(rest, previous) {
                Some(len) => {
                    out.link(&rest[..len], &rest[..len]);
                    len
                }
                None => 0,
            },
            _ => 0,
        };
        let consumed = match consumed {
            0 => {
                out.push(c);
                c.len_utf8()
            }
            consumed => consumed,
        };
        previous = src[..index + consumed].chars().next_back();
        index += consumed;
    }
}

/// `**bold**` or `*italic*`; returns how much of `rest` it took.
fn emphasis(
    rest: &str,
    mark: &str,
    kind: SpanKind,
    out: &mut RichBuilder,
    links: bool,
    no_close: &mut bool,
) -> usize {
    let inner = &rest[mark.len()..];
    if inner.starts_with(char::is_whitespace) {
        return 0;
    }
    let Some(end) = closer(inner, mark) else {
        *no_close = true;
        return 0;
    };
    if end == 0 {
        return 0;
    }
    let start = out.len();
    parse(&inner[..end], out, links);
    out.span(start, kind);
    mark.len() * 2 + end
}

/// `_italic_`, which only closes before the end of a word.
fn underscore(rest: &str, out: &mut RichBuilder, links: bool, no_close: &mut bool) -> usize {
    let inner = &rest[1..];
    if inner.starts_with(char::is_whitespace) {
        return 0;
    }
    let mut from = 0;
    while let Some(end) = closer(&inner[from..], "_").map(|end| from + end) {
        let after = inner[end + 1..].chars().next();
        if end > 0 && !after.is_some_and(|c| c.is_alphanumeric() || c == '_') {
            let start = out.len();
            parse(&inner[..end], out, links);
            out.span(start, SpanKind::Italic);
            return end + 2;
        }
        from = end + 1;
    }
    *no_close = true;
    0
}

/// Where `mark` next appears in `text` outside escapes, links and the other
/// emphasis mark (`*` skips over `**`).
fn closer(text: &str, mark: &str) -> Option<usize> {
    let mut index = 0;
    let mut no_bold = false;
    let mut bracket_until = 0usize;
    while index < text.len() {
        let rest = &text[index..];
        let first = rest.as_bytes()[0];
        if first == b'\\' {
            index += 1 + rest[1..].chars().next().map_or(0, char::len_utf8);
            continue;
        }
        if mark == "*" && first == b'*' && rest.starts_with("**") {
            if no_bold {
                index += 2;
            } else {
                match closer(&rest[2..], "**") {
                    Some(end) => index += end + 4,
                    None => {
                        no_bold = true;
                        index += 2;
                    }
                }
            }
            continue;
        }
        if rest.starts_with(mark) {
            return Some(index);
        }
        if first == b'[' && index >= bracket_until {
            if let Some(masked) = link::masked(rest) {
                index += masked.len;
                continue;
            }
            let line_end = rest.find('\n').unwrap_or(rest.len());
            if !rest[1..line_end].contains(']') {
                bracket_until = index + line_end;
            }
        }
        index += rest.chars().next().map_or(1, char::len_utf8);
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::markup::Span;

    fn spans(rich: &Rich) -> Vec<(&str, SpanKind)> {
        rich.spans
            .iter()
            .map(|Span { range, kind }| (&rich.text[range.clone()], kind.clone()))
            .collect()
    }

    fn link(url: &str) -> SpanKind {
        SpanKind::Link(url.to_owned().into())
    }

    #[test]
    fn reads_an_fxtwitter_post_body() {
        let rich = inline(
            "Four more years\\. [t.co/bAJE6Vom](http://t.co/bAJE6Vom)\n\n\
             **[💬](https://x.com/i/status/1) 47\\.0K\u{2002}[🔁](https://x.com/i/status/1) 9\\.1K**",
        );

        assert_eq!(
            rich.text,
            "Four more years. t.co/bAJE6Vom\n\n💬 47.0K\u{2002}🔁 9.1K"
        );
        assert_eq!(
            spans(&rich),
            [
                ("t.co/bAJE6Vom", link("http://t.co/bAJE6Vom")),
                ("💬 47.0K\u{2002}🔁 9.1K", SpanKind::Bold),
                ("💬", link("https://x.com/i/status/1")),
                ("🔁", link("https://x.com/i/status/1")),
            ]
        );
    }

    #[test]
    fn splits_an_fxtwitter_quote_into_its_own_block() {
        let blocks = blocks(
            "Look at this\n\n\
             > **[Quoting](https://x.com/a/status/2) Ann \\([@ann](https://x.com/ann)\\)**\n\
             > \u{FE00}\n\
             > original",
        );

        let [Block::Paragraph(paragraph), Block::Quote(quote)] = blocks.as_slice() else {
            panic!("expected a paragraph then a quote: {blocks:?}");
        };
        assert_eq!(paragraph.text, "Look at this");
        assert_eq!(quote.text, "Quoting Ann (@ann)\n\noriginal");
        assert_eq!(
            spans(quote),
            [
                ("Quoting Ann (@ann)", SpanKind::Bold),
                ("Quoting", link("https://x.com/a/status/2")),
                ("@ann", link("https://x.com/ann")),
            ]
        );
    }

    #[test]
    fn emphasis_needs_both_marks() {
        let rich = inline("a *b* c_d_e _f_ 2 * 3 **g h** *i **j** k*");

        assert_eq!(rich.text, "a b c_d_e f 2 * 3 g h i j k");
        assert_eq!(
            spans(&rich),
            [
                ("b", SpanKind::Italic),
                ("f", SpanKind::Italic),
                ("g h", SpanKind::Bold),
                ("i j k", SpanKind::Italic),
                ("j", SpanKind::Bold),
            ]
        );
    }

    #[test]
    fn finds_bare_and_bracketed_links_but_not_inside_words() {
        let rich = inline("see https://a.test/x. or <https://b.test/y.> notahttps://c.test");

        assert_eq!(
            rich.text,
            "see https://a.test/x. or https://b.test/y. notahttps://c.test"
        );
        assert_eq!(
            spans(&rich),
            [
                ("https://a.test/x", link("https://a.test/x")),
                ("https://b.test/y.", link("https://b.test/y.")),
            ]
        );
    }

    #[test]
    fn escapes_keep_marks_literal() {
        let rich = inline(r"\*not italic\* \[nor\](https://a.test) a\b");

        assert_eq!(rich.text, r"*not italic* [nor](https://a.test) a\b");
        assert_eq!(spans(&rich), [("https://a.test", link("https://a.test"))]);
    }
}
