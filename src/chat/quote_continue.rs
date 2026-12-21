//! Shift+Enter inside a `> ` quote carries the quote onto the new line, the
//! way a list carries its bullet; on a quote line left empty it ends the
//! quote instead.

use std::ops::Range;

/// What a new line at the cursor does to the draft.
#[derive(Debug, PartialEq)]
pub enum NewLine {
    /// Insert this at the cursor.
    Insert(&'static str),
    /// Delete this empty quote marker, leaving the line plain.
    EndQuote(Range<usize>),
}

/// The new line for a cursor at `cursor` in `draft`, or `None` when it's an
/// ordinary one.
pub fn new_line(draft: &str, cursor: usize) -> Option<NewLine> {
    let start = draft[..cursor].rfind('\n').map_or(0, |at| at + 1);
    let end = draft[cursor..]
        .find('\n')
        .map_or(draft.len(), |at| cursor + at);
    let line = &draft[start..end];
    // `>>> ` already quotes everything after it.
    if !line.starts_with("> ") || line.starts_with(">>> ") || cursor < start + 2 {
        return None;
    }
    match line.trim_end() == ">" {
        true => Some(NewLine::EndQuote(start..end)),
        false => Some(NewLine::Insert("\n> ")),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_quoted_line_carries_its_quote() {
        assert_eq!(new_line("> hi", 4), Some(NewLine::Insert("\n> ")));
        assert_eq!(new_line("a\n> hi\nb", 6), Some(NewLine::Insert("\n> ")));
    }

    #[test]
    fn an_empty_quote_line_ends_the_quote() {
        assert_eq!(new_line("> hi\n> ", 7), Some(NewLine::EndQuote(5..7)));
    }

    #[test]
    fn other_lines_break_as_usual() {
        assert_eq!(new_line("hi", 2), None);
        assert_eq!(new_line(">>> all", 7), None);
        assert_eq!(new_line("> hi\nplain", 10), None);
        // Before the marker, the quote moves down with its line.
        assert_eq!(new_line("> hi", 0), None);
    }
}
