//! Ordered and unordered lists, nested by two spaces a level.

use std::ops::Range;

use super::lines::{Joined, Line};
use super::{Block, Inline, Item, code, inline};

/// How deep lists nest.
const DEPTH: usize = 9;

pub struct Marker<'a> {
    pub ordered: bool,
    /// Two leading spaces a level.
    level: usize,
    marker: Range<usize>,
    ordinal: Option<u64>,
    pub content: Line<'a>,
}

/// `- item`, `* item` or `3. item`, indented or not.
pub fn marker(line: Line<'_>) -> Option<Marker<'_>> {
    let indent = line.indent();
    let rest = line.skip(indent);
    let bytes = rest.text.as_bytes();
    let (ordered, len, ordinal) = match bytes.first()? {
        b'*' | b'-' if bytes.get(1) == Some(&b' ') => (false, 2, None),
        b'0'..=b'9' => {
            let digits = rest.text.len()
                - rest
                    .text
                    .trim_start_matches(|c: char| c.is_ascii_digit())
                    .len();
            if !rest.text[digits..].starts_with(". ") {
                return None;
            }
            (
                true,
                digits + 2,
                Some(rest.text[..digits].parse().unwrap_or(1)),
            )
        }
        _ => return None,
    };
    Some(Marker {
        ordered,
        level: indent / 2,
        marker: rest.start..rest.start + len,
        ordinal,
        content: rest.skip(len),
    })
}

/// The list starting at `lines[index]`, and the line after it.
pub fn parse(lines: &[Line], index: usize) -> Option<(Block, usize)> {
    let first = marker(lines[index])?;
    Some(list(lines, index, first.ordered, first.level, 0))
}

fn list(
    lines: &[Line],
    mut index: usize,
    ordered: bool,
    level: usize,
    depth: usize,
) -> (Block, usize) {
    let mut items: Vec<Item> = Vec::new();
    while index < lines.len() {
        let line = lines[index];
        let trimmed = line.trim_start().text;
        if trimmed.is_empty()
            || trimmed.starts_with('#')
            || trimmed.starts_with("> ")
            || trimmed.starts_with(">>> ")
        {
            break;
        }
        if let Some(found) = marker(line) {
            if found.level < level || (found.level == level && found.ordered != ordered) {
                break;
            }
            if found.level == level {
                let ordinal = ordered.then(|| match items.first() {
                    None => found.ordinal.unwrap_or(1),
                    Some(first) => first.ordinal.unwrap_or(1) + items.len() as u64,
                });
                let mut blocks = Vec::new();
                index += 1;
                if let Some(inner) = marker(found.content) {
                    let mut nested = vec![Item {
                        marker: inner.marker,
                        ordinal: None,
                        blocks: vec![Block::Paragraph(line_inline(inner.content))],
                    }];
                    if let Some((Block::List { items: more, .. }, next)) =
                        nested_list(lines, index, level, depth)
                    {
                        nested.extend(more);
                        index = next;
                    }
                    blocks.push(Block::List {
                        ordered: inner.ordered,
                        items: nested,
                    });
                } else {
                    blocks.push(Block::Paragraph(line_inline(found.content)));
                    if let Some((nested, next)) = nested_list(lines, index, level, depth) {
                        blocks.push(nested);
                        index = next;
                    }
                }
                items.push(Item {
                    marker: found.marker,
                    ordinal,
                    blocks,
                });
            } else if found.level == level + 1 && depth < DEPTH {
                let (nested, next) = list(lines, index, found.ordered, found.level, depth + 1);
                if let Some(last) = items.last_mut() {
                    last.blocks.push(nested);
                }
                index = next;
            } else {
                break;
            }
        } else if line.indent() > level * 2 {
            let Some(last) = items.last_mut() else {
                break;
            };
            let content = line.trim_start();
            if content.text.starts_with("```")
                && let Some(fenced) = code::parse(lines, index, content, line.indent())
            {
                last.blocks.push(Block::Code(fenced.block));
                index = fenced.next;
                if let Some(rest) = fenced.rest {
                    continue_item(last, line_inline(rest));
                    index += 1;
                }
                continue;
            }
            continue_item(last, line_inline(content));
            index += 1;
        } else {
            break;
        }
    }
    (Block::List { ordered, items }, index)
}

fn nested_list(lines: &[Line], index: usize, level: usize, depth: usize) -> Option<(Block, usize)> {
    let found = marker(*lines.get(index)?)?;
    (found.level > level && depth < DEPTH)
        .then(|| list(lines, index, found.ordered, found.level, depth + 1))
}

fn line_inline(line: Line) -> Vec<Inline> {
    inline::parse(&Joined::new(&[line]))
}

/// A line under an item that carries on its text.
fn continue_item(item: &mut Item, content: Vec<Inline>) {
    if content.is_empty() {
        return;
    }
    match item.blocks.last_mut() {
        Some(Block::Paragraph(inlines)) => {
            let at = inlines.last().map_or(0, end);
            inlines.push(Inline::Break(at));
            inlines.extend(content);
        }
        _ => item.blocks.push(Block::Paragraph(content)),
    }
}

fn end(node: &Inline) -> usize {
    match node {
        Inline::Text(range) | Inline::Escape(range) | Inline::Mention(range) => range.end,
        Inline::Break(at) => at + 1,
        Inline::Format(format) => format.span.end,
        Inline::CustomEmoji { span, .. }
        | Inline::Code { span, .. }
        | Inline::Link { span, .. }
        | Inline::AutoLink { span, .. }
        | Inline::Timestamp { span, .. } => span.end,
    }
}
