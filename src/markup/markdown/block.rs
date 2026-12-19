//! Blocks: quotes, alerts, lists, spoilers, code, headings, subtext, tables
//! and paragraphs, tried in that order on each line.

use super::lines::{self, Joined, Line};
use super::text::visible;
use super::{AlertKind, Block, Inline, code, inline, list, table};

/// Which quotes may start here; a quote holds no other quote.
#[derive(Clone, Copy)]
struct Allow {
    quote: bool,
    multiline: bool,
}

const TOP: Allow = Allow {
    quote: true,
    multiline: true,
};
const IN_QUOTE: Allow = Allow {
    quote: false,
    multiline: false,
};

pub fn parse(source: &str) -> Vec<Block> {
    blocks(&lines::split(source), TOP)
}

fn blocks(lines: &[Line], allow: Allow) -> Vec<Block> {
    let mut out = Vec::new();
    let mut index = 0;
    while index < lines.len() {
        if lines[index].is_blank() {
            let blank = lines[index..]
                .iter()
                .take_while(|line| line.is_blank())
                .count();
            index += blank;
            let between = !out.is_empty() && index < lines.len();
            let by_heading = matches!(out.last(), Some(Block::Heading { .. }))
                || heading(lines[index.min(lines.len() - 1)].trim_start()).is_some();
            if between && !by_heading {
                out.push(Block::Blank(blank));
            }
            continue;
        }
        let (found, next, rest) = block(lines, index, allow);
        out.extend(found);
        if let Some(rest) = rest {
            out.extend(blocks(&[rest], allow));
        }
        index = next;
    }
    out
}

/// The blocks at `lines[index]`, the line after them, and text left over
/// on their last line.
fn block<'a>(
    lines: &[Line<'a>],
    index: usize,
    allow: Allow,
) -> (Vec<Block>, usize, Option<Line<'a>>) {
    let line = lines[index].trim_start();
    if allow.multiline
        && let Some(content) = line.text.strip_prefix(">>> ")
    {
        let first = line.skip(line.text.len() - content.len());
        let mut inside = vec![first];
        inside.extend_from_slice(&lines[index + 1..]);
        let quote = Block::Quote {
            markers: vec![line.start..first.start],
            blocks: blocks(
                &inside,
                Allow {
                    quote: true,
                    multiline: false,
                },
            ),
        };
        return (vec![quote], lines.len(), None);
    }
    if allow.quote && line.text.starts_with("> ") {
        let (quote, next) = quote(lines, index);
        return (vec![quote], next, None);
    }
    if let Some((found, next)) = list::parse(lines, index) {
        return (vec![found], next, None);
    }
    if let Some(after) = line.text.strip_prefix("||")
        && !after.contains("||")
    {
        return spoiler(lines, index, line, allow);
    }
    if let Some(at) = code::unescaped_fence(line.text) {
        let before = Line {
            start: line.start,
            text: &line.text[..at],
        };
        if !code::leaves_code_open(before.text)
            && let Some(fenced) = code::parse(lines, index, line.skip(at), 0)
        {
            let mut found = Vec::new();
            if at > 0 {
                found.push(Block::Paragraph(inline::parse(&Joined::new(&[before]))));
            }
            found.push(Block::Code(fenced.block));
            return (found, fenced.next, fenced.rest);
        }
    }
    if let Some(content) = line.text.strip_prefix("-# ") {
        let lone = vec![paragraph(&lines[index..=index])];
        if content.starts_with(' ') || !visible(content) {
            return (lone, index + 1, None);
        }
        let subtext = Block::Subtext {
            marker: line.start..line.start + 3,
            content: line_inline(line.skip(3)),
        };
        return (vec![subtext], index + 1, None);
    }
    if let Some((level, len)) = heading(line) {
        let heading = Block::Heading {
            level,
            marker: line.start..line.start + len,
            content: line_inline(line.skip(len)),
        };
        return (vec![heading], index + 1, None);
    }
    if line.text.contains('|')
        && let Some((table, next)) = table::parse(lines, index)
    {
        return (vec![Block::Table(table)], next, None);
    }
    let end = paragraph_end(lines, index, allow);
    (vec![paragraph(&lines[index..end])], end, None)
}

fn line_inline(line: Line) -> Vec<Inline> {
    inline::parse(&Joined::new(&[line]))
}

fn paragraph(lines: &[Line]) -> Block {
    let mut content = inline::parse(&Joined::new(lines));
    while matches!(content.last(), Some(Inline::Break(_))) {
        content.pop();
    }
    Block::Paragraph(content)
}

/// `#` to `####`, a space, then something to read: the level, and how long
/// the marker with its space is.
fn heading(line: Line) -> Option<(u8, usize)> {
    let hashes = line.text.len() - line.text.trim_start_matches('#').len();
    let rest = &line.text[hashes..];
    ((1..=4).contains(&hashes) && rest.starts_with(' ') && visible(rest))
        .then_some((hashes as u8, hashes + 1))
}

/// Where a paragraph starting at `lines[index]` ends. Blank lines stay in it
/// unless what follows them starts a block.
fn paragraph_end(lines: &[Line], index: usize, allow: Allow) -> usize {
    let mut end = index + 1;
    while end < lines.len() {
        if lines[end].is_blank() {
            let next = end
                + lines[end..]
                    .iter()
                    .take_while(|line| line.is_blank())
                    .count();
            if next == lines.len() || breaks_paragraph(lines, next, allow) {
                break;
            }
            end = next;
        } else if breaks_paragraph(lines, end, allow) {
            break;
        } else {
            end += 1;
        }
    }
    end
}

fn breaks_paragraph(lines: &[Line], index: usize, allow: Allow) -> bool {
    let line = lines[index].trim_start();
    let text = line.text;
    heading(line).is_some()
        || text.starts_with("-#")
        || text.starts_with("```")
        || list::marker(lines[index]).is_some()
        || (allow.multiline && text.starts_with(">>> "))
        || (allow.quote && text.starts_with("> "))
        || (text.contains('|') && table::starts(lines, index))
        || code::unescaped_fence(text).is_some_and(|at| !code::leaves_code_open(&text[..at]))
}

/// Consecutive `> ` lines: a quote, or an alert when its first line is
/// `[!NOTE]` or one of its kin.
fn quote(lines: &[Line], index: usize) -> (Block, usize) {
    let mut markers = Vec::new();
    let mut inside = Vec::new();
    let mut next = index;
    while let Some(line) = lines.get(next).map(Line::trim_start)
        && (line.text.starts_with("> ") || (next > index && line.text == ">"))
    {
        let len = 2.min(line.text.len());
        markers.push(line.start..line.start + len);
        inside.push(line.skip(len));
        next += 1;
    }
    if let Some((kind, len)) = alert(inside[0].text) {
        let first = inside[0].skip(len).trim_start();
        if first.text.trim().is_empty() {
            inside.remove(0);
        } else {
            inside[0] = first;
        }
        markers[0].end = first.start;
        let alert = Block::Alert {
            kind,
            markers,
            blocks: blocks(&inside, IN_QUOTE),
        };
        return (alert, next);
    }
    let quote = Block::Quote {
        markers,
        blocks: blocks(&inside, IN_QUOTE),
    };
    (quote, next)
}

fn alert(text: &str) -> Option<(AlertKind, usize)> {
    let label = text.strip_prefix("[!")?;
    let close = label.find(']')?;
    let kind = match label[..close].to_ascii_uppercase().as_str() {
        "NOTE" => AlertKind::Note,
        "TIP" => AlertKind::Tip,
        "IMPORTANT" => AlertKind::Important,
        "WARNING" => AlertKind::Warning,
        "CAUTION" => AlertKind::Caution,
        _ => return None,
    };
    Some((kind, close + 3))
}

/// `||` alone on a line, through the next line holding `||`. Left open, the
/// rest of the message stays as written.
fn spoiler<'a>(
    lines: &[Line<'a>],
    index: usize,
    line: Line<'a>,
    allow: Allow,
) -> (Vec<Block>, usize, Option<Line<'a>>) {
    let raw = || (vec![raw(&lines[index..], line)], lines.len(), None);
    let Some(closing) = (index + 1..lines.len()).find(|at| lines[*at].text.contains("||")) else {
        return raw();
    };
    let open = line.start..line.start + 2;
    let mut inside = Vec::new();
    let first = line.skip(2);
    if !first.is_blank() {
        inside.push(first);
    }
    inside.extend_from_slice(&lines[index + 1..closing]);
    let last = lines[closing];
    let at = last.text.find("||").unwrap_or(0);
    let before = Line {
        start: last.start,
        text: &last.text[..at],
    };
    if !before.is_blank() {
        inside.push(before);
    }
    if !inside.iter().any(|line| visible(line.text)) {
        return raw();
    }
    let rest = last.skip(at + 2);
    let spoiler = Block::Spoiler {
        markers: vec![open, last.start + at..last.start + at + 2],
        blocks: blocks(&inside, allow),
    };
    let rest = (!rest.is_blank()).then_some(rest);
    (vec![spoiler], closing + 1, rest)
}

/// Lines shown as written, with their breaks.
fn raw(lines: &[Line], first: Line) -> Block {
    let mut content = Vec::new();
    for (index, line) in lines.iter().enumerate() {
        let line = if index == 0 { first } else { *line };
        if index > 0 {
            content.push(Inline::Break(line.start.saturating_sub(1)));
        }
        if !line.text.is_empty() {
            content.push(Inline::Text(line.range()));
        }
    }
    while matches!(content.last(), Some(Inline::Break(_))) {
        content.pop();
    }
    Block::Paragraph(content)
}
