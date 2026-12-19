//! Character classes the scanners agree on.

/// Whitespace for delimiter flanking; `0` stands for the edge of the text.
pub fn is_space(byte: u8) -> bool {
    matches!(byte, 0 | b'\t' | b'\n' | b'\r' | b' ')
}

pub fn is_punctuation(byte: u8) -> bool {
    matches!(byte, 33..=47 | 58..=64 | 91..=96 | 123..=126)
}

/// The byte at `index`, or `0` past either end.
pub fn byte_at(text: &str, index: usize) -> u8 {
    text.as_bytes().get(index).copied().unwrap_or(0)
}

/// Whether `text` has something a reader would see.
pub fn visible(text: &str) -> bool {
    text.chars().any(|c| {
        !c.is_whitespace()
            && !matches!(
                c,
                '\0' | '\u{00ad}'
                    | '\u{034f}'
                    | '\u{061c}'
                    | '\u{115f}'
                    | '\u{1160}'
                    | '\u{17b4}'
                    | '\u{17b5}'
                    | '\u{180e}'
                    | '\u{200b}'..='\u{200f}'
                    | '\u{202a}'..='\u{202e}'
                    | '\u{2060}'..='\u{2069}'
                    | '\u{2800}'
                    | '\u{3164}'
                    | '\u{fe00}'..='\u{fe0f}'
                    | '\u{feff}'
                    | '\u{ffa0}'
                    | '\u{e0100}'..='\u{e01ef}'
            )
    })
}

/// A run of `byte` starting at `index`: where it ends.
pub fn run_end(text: &str, index: usize, byte: u8) -> usize {
    let bytes = text.as_bytes();
    let mut end = index;
    while end < bytes.len() && bytes[end] == byte {
        end += 1;
    }
    end
}

/// Left-flanking: the delimiter can open.
pub fn left_flanking(previous: u8, next: u8) -> bool {
    !is_space(next) && (!is_punctuation(next) || is_space(previous) || is_punctuation(previous))
}

/// Right-flanking: the delimiter can close.
pub fn right_flanking(previous: u8, next: u8) -> bool {
    !is_space(previous) && (!is_punctuation(previous) || is_space(next) || is_punctuation(next))
}

pub fn can_open_single(marker: u8, previous: u8, next: u8) -> bool {
    left_flanking(previous, next)
        && (marker != b'_' || !right_flanking(previous, next) || is_punctuation(previous))
}

pub fn can_close_single(marker: u8, previous: u8, next: u8) -> bool {
    right_flanking(previous, next)
        && (marker != b'_' || !left_flanking(previous, next) || is_punctuation(next))
}
