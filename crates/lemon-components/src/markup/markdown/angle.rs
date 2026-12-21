//! What a `<…>` tag is: a custom emoji, a timestamp, a mention or a link.

use std::ops::Range;

use super::TimestampStyle;
use crate::markup::link;

#[derive(Debug, PartialEq)]
pub enum Tag {
    /// `<:name:id>` or `<a:name:id>`.
    Emoji(u64, bool),
    Timestamp(i64, TimestampStyle),
    Mention,
    /// The URL's range inside the tag.
    Link(Range<usize>),
}

/// Reads `tag`, which runs from a `<` through the first `>` after it.
pub fn read(tag: &str) -> Option<Tag> {
    let inner = tag.strip_prefix('<')?.strip_suffix('>')?;
    if let Some((id, animated)) = emoji(inner) {
        return Some(Tag::Emoji(id, animated));
    }
    if let Some((unix, style)) = timestamp(inner) {
        return Some(Tag::Timestamp(unix, style));
    }
    if mention(inner) {
        return Some(Tag::Mention);
    }
    let (url, len) = link::angle(tag)?;
    (len == tag.len()).then_some(Tag::Link(url))
}

fn digits(text: &str) -> bool {
    !text.is_empty() && text.bytes().all(|byte| byte.is_ascii_digit())
}

fn emoji(inner: &str) -> Option<(u64, bool)> {
    let (rest, animated) = match inner.strip_prefix("a:") {
        Some(rest) => (rest, true),
        None => (inner.strip_prefix(':')?, false),
    };
    let (name, id) = rest.split_once(':')?;
    if name.is_empty()
        || !name
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || byte == b'_')
        || !digits(id)
    {
        return None;
    }
    Some((id.parse().ok()?, animated))
}

fn mention(inner: &str) -> bool {
    let id = ["@&", "@!", "@", "#"]
        .iter()
        .find_map(|prefix| inner.strip_prefix(prefix));
    id.is_some_and(digits)
}

fn timestamp(inner: &str) -> Option<(i64, TimestampStyle)> {
    let rest = inner.strip_prefix("t:")?;
    let (unix, style) = match rest.split_once(':') {
        Some((unix, style)) => (unix, Some(style)),
        None => (rest, None),
    };
    if !digits(unix) || style.is_some_and(|style| style.contains(':')) {
        return None;
    }
    let unix = unix.parse::<i64>().ok()?;
    if unix == 0 || unix > 8_640_000_000_000 {
        return None;
    }
    let style = match style.map(|style| style.bytes().next()) {
        None => TimestampStyle::ShortDateTime,
        Some(None) => return None,
        Some(Some(first)) => match first {
            b't' => TimestampStyle::ShortTime,
            b'T' => TimestampStyle::LongTime,
            b'd' => TimestampStyle::ShortDate,
            b'D' => TimestampStyle::LongDate,
            b'f' => TimestampStyle::ShortDateTime,
            b'F' => TimestampStyle::LongDateTime,
            b's' => TimestampStyle::ShortDateShortTime,
            b'S' => TimestampStyle::ShortDateMediumTime,
            b'R' => TimestampStyle::Relative,
            _ => return None,
        },
    };
    Some((unix, style))
}
