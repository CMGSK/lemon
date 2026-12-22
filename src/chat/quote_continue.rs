use std::ops::Range;

#[derive(Debug, PartialEq)]
pub enum NewLine {
    Insert(&'static str),
    EndQuote(Range<usize>),
}

pub fn new_line(draft: &str, cursor: usize) -> Option<NewLine> {
    let start = draft[..cursor].rfind('\n').map_or(0, |at| at + 1);
    let end = draft[cursor..]
        .find('\n')
        .map_or(draft.len(), |at| cursor + at);
    let line = &draft[start..end];
    if !line.starts_with("> ") || line.starts_with(">>> ") || cursor < start + 2 {
        return None;
    }
    match line.trim_end() == ">" {
        true => Some(NewLine::EndQuote(start..end)),
        false => Some(NewLine::Insert("\n> ")),
    }
}
