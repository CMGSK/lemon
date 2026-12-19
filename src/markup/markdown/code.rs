//! Fenced code blocks.

use super::CodeBlock;
use super::lines::Line;
use super::text::{run_end, visible};

/// A code block, the line after it, and any text after its closing fence,
/// which reads as a line of its own.
pub struct Fenced<'a> {
    pub block: CodeBlock,
    pub next: usize,
    pub rest: Option<Line<'a>>,
}

/// The code block whose opening fence starts `first`, which is `lines[index]`
/// or the part of it from a fence on. `indent` is the list indent its
/// content lines drop.
pub fn parse<'a>(
    lines: &[Line<'a>],
    index: usize,
    first: Line<'a>,
    indent: usize,
) -> Option<Fenced<'a>> {
    let len = run_end(first.text, 0, b'`');
    if len < 3 {
        return None;
    }
    let fence = "`".repeat(len);
    let open = first.start..first.start + len;
    let after = first.skip(len);
    if let Some(close) = after.text.find(&fence) {
        let code = after.text[..close].to_owned();
        if !visible(&code) {
            return None;
        }
        let close = after.skip(close);
        let rest = close.skip(len);
        return Some(Fenced {
            block: CodeBlock {
                text: code + "\n",
                language: None,
                fences: vec![open, close.start..close.start + len],
                lines: vec![after.start..close.start],
            },
            next: index + 1,
            rest: (!rest.text.is_empty()).then_some(rest),
        });
    }
    let language = valid_language(after.text).then(|| after.text.trim().to_owned());
    let closing = (index + 1..lines.len())
        .find(|line| closing_fence(lines[*line].trim_start().text, len).is_some())?;
    let mut text = String::new();
    let mut ranges = Vec::new();
    let mut push = |line: Line| {
        text.push_str(line.text);
        text.push('\n');
        ranges.push(line.range());
    };
    if language.is_none() && !after.is_blank() {
        push(after);
    }
    let unindent = |line: Line<'a>| {
        if indent > 0 && line.indent() >= indent {
            line.skip(indent)
        } else {
            line
        }
    };
    for line in &lines[index + 1..closing] {
        push(unindent(*line));
    }
    let line = lines[closing];
    let trimmed = line.trim_start();
    let (at, count) = closing_fence(trimmed.text, len)?;
    let fence_at = trimmed.skip(at);
    let prefix = Line {
        start: line.start,
        text: &line.text[..fence_at.start - line.start],
    };
    let prefix = unindent(prefix);
    if !prefix.text.is_empty() {
        push(prefix);
    }
    if !visible(&text) {
        return None;
    }
    let trailing = fence_at.skip(count);
    let rest = if !trailing.is_blank() {
        Some(trailing)
    } else if count > len {
        Some(fence_at.skip(len))
    } else {
        None
    };
    let close_len = if rest.is_some() { len } else { count };
    Some(Fenced {
        block: CodeBlock {
            language,
            text,
            fences: vec![
                open.start..after.end(),
                fence_at.start..fence_at.start + close_len,
            ],
            lines: ranges,
        },
        next: if rest.is_some() { closing } else { closing + 1 },
        rest,
    })
}

/// Where a closing fence of at least `len` backticks sits in `line`, and how
/// many backticks it has.
fn closing_fence(line: &str, len: usize) -> Option<(usize, usize)> {
    let at = line.find(&"`".repeat(len))?;
    let end = run_end(line, at, b'`');
    let trailing = &line[end..];
    let ends = matches!(trailing.bytes().next(), None | Some(b' ' | b'\t'));
    (ends || trailing.contains(&"`".repeat(len))).then_some((at, end - at))
}

/// Whether the rest of an opening fence line names a language.
fn valid_language(rest: &str) -> bool {
    let token = rest.trim_end();
    !token.is_empty()
        && !rest.starts_with(char::is_whitespace)
        && token
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || b"_+.#/-".contains(&byte))
}

/// The first ``` in `line` that no odd run of backslashes escapes.
pub fn unescaped_fence(line: &str) -> Option<usize> {
    let mut from = 0;
    while let Some(offset) = line[from..].find("```") {
        let at = from + offset;
        let slashes = line[..at].len() - line[..at].trim_end_matches('\\').len();
        if slashes.is_multiple_of(2) {
            return Some(at);
        }
        from = at + 1;
    }
    None
}

/// Whether `text` leaves an inline code span open: backtick runs open and
/// close it in pairs of equal length.
pub fn leaves_code_open(text: &str) -> bool {
    let mut open: Option<usize> = None;
    let mut index = 0;
    while index < text.len() {
        if text.as_bytes()[index] == b'`' {
            let end = run_end(text, index, b'`');
            let len = end - index;
            open = match open {
                Some(opened) if opened == len => None,
                None => Some(len),
                kept => kept,
            };
            index = end;
        } else {
            index += 1;
        }
    }
    open.is_some()
}
