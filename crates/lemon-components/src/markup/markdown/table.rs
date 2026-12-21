//! Pipe tables: a header row, an alignment row, then at least one body row.

use super::lines::{Joined, Line};
use super::{Align, Inline, Table, inline};

/// Whether a table starts at `lines[index]`.
pub fn starts(lines: &[Line], index: usize) -> bool {
    header(lines, index).is_some()
}

/// The table starting at `lines[index]`, and the line after it.
pub fn parse(lines: &[Line], index: usize) -> Option<(Table, usize)> {
    let (header, align) = header(lines, index)?;
    let columns = header.len();
    let mut rows = Vec::new();
    let mut next = index + 2;
    while next < lines.len() && body_line(trim(lines[next]).text) {
        let mut cells = split(trim(lines[next]));
        cells.resize(
            columns,
            Line {
                start: lines[next].end(),
                text: "",
            },
        );
        rows.push(cells.into_iter().map(cell).collect());
        next += 1;
    }
    let table = Table {
        header: header.into_iter().map(cell).collect(),
        align,
        rows,
        source: lines[index].start..lines[next - 1].end(),
    };
    Some((table, next))
}

fn header<'a>(lines: &[Line<'a>], index: usize) -> Option<(Vec<Line<'a>>, Vec<Align>)> {
    let (head, rule, body) = (
        lines.get(index)?,
        lines.get(index + 1)?,
        lines.get(index + 2)?,
    );
    let (head, rule) = (trim(*head), trim(*rule));
    let rule_only = rule
        .text
        .bytes()
        .all(|byte| matches!(byte, b' ' | b':' | b'-' | b'|' | b'\\' | b'\t'));
    if !head.text.contains('|')
        || !rule.text.contains('|')
        || !rule_only
        || !body_line(trim(*body).text)
    {
        return None;
    }
    let cells = split(head);
    if cells.is_empty() || cells.iter().all(|cell| cell.text.trim().is_empty()) {
        return None;
    }
    let align = split(rule)
        .into_iter()
        .map(|cell| alignment(cell.text))
        .collect::<Option<Vec<_>>>()?;
    (!align.is_empty() && align.len() == cells.len()).then_some((cells, align))
}

fn alignment(cell: &str) -> Option<Align> {
    let rule = cell.trim();
    if !rule.contains('-')
        || !rule
            .bytes()
            .all(|byte| matches!(byte, b' ' | b':' | b'-' | b'|'))
    {
        return None;
    }
    Some(match (rule.starts_with(':'), rule.ends_with(':')) {
        (true, true) => Align::Center,
        (true, false) => Align::Left,
        (false, true) => Align::Right,
        (false, false) => Align::None,
    })
}

fn body_line(text: &str) -> bool {
    text.contains('|') && !breaks_table(text)
}

/// A line that starts some other block.
fn breaks_table(text: &str) -> bool {
    let bytes = text.as_bytes();
    match bytes.first() {
        Some(b'#' | b'>' | b'-' | b'*') => true,
        Some(first) if first.is_ascii_digit() => bytes[1..bytes.len().min(4)].contains(&b'.'),
        _ => false,
    }
}

fn trim(line: Line) -> Line {
    line.trim_start().trim_end()
}

/// The cells of a row, without its outer pipes. A `\|` stays in its cell.
fn split(line: Line) -> Vec<Line> {
    let mut row = line;
    if row.text.starts_with('|') {
        row = row.skip(1);
    }
    if let Some(text) = row.text.strip_suffix('|') {
        row.text = text;
    }
    if row.text.is_empty() {
        return Vec::new();
    }
    let bytes = row.text.as_bytes();
    let mut cells = Vec::new();
    let mut start = 0;
    let mut index = 0;
    while index < bytes.len() {
        match bytes[index] {
            b'\\' if bytes.get(index + 1) == Some(&b'|') => index += 2,
            b'|' => {
                cells.push(Line {
                    start: row.start + start,
                    text: &row.text[start..index],
                });
                index += 1;
                start = index;
            }
            _ => index += 1,
        }
    }
    cells.push(row.skip(start));
    cells
}

fn cell(line: Line) -> Vec<Inline> {
    inline::parse(&Joined::new(&[trim(line)]))
}
