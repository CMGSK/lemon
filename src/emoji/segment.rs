use std::fmt::Write as _;

use unicode_segmentation::UnicodeSegmentation as _;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Segment<'a> {
    Text(&'a str),
    Emoji(&'a str),
}

/// Fast-path check for whether `text` could contain any emoji segment.
///
/// Rejects ASCII, mention padding (`\u{2005}`, `\u{2060}`, `\u{00A0}`), Latin,
/// Cyrillic, Arabic, and CJK text without running grapheme segmentation or
/// querying the emoji table.
#[inline]
pub fn may_contain_emoji(text: &str) -> bool {
    if text.is_ascii() {
        return false;
    }
    text.chars().any(may_trigger_emoji)
}

#[inline]
fn may_trigger_emoji(c: char) -> bool {
    matches!(
        c,
        '\u{203C}'
            | '\u{2049}'
            | '\u{20E3}'
            | '\u{2122}'..='\u{2B55}'
            | '\u{3030}'
            | '\u{303D}'
            | '\u{3297}'
            | '\u{3299}'
            | '\u{FE0F}'
            | '\u{1F000}'..
    )
}

/// Emoji as the browser draws them in plain text: a text-default character
/// such as © or ☺ is emoji only with U+FE0F.
pub fn segments(text: &str) -> Vec<Segment<'_>> {
    split(text, is_fully_qualified)
}

/// Emoji as Fluxer's markdown parser finds them in message content.
pub fn message_segments(text: &str) -> Vec<Segment<'_>> {
    split(text, is_message_emoji)
}

/// The image name Fluxer's CDN serves an emoji under: hex code points joined
/// by dashes, without U+FE0F unless the emoji is a ZWJ sequence.
pub fn codepoints(emoji: &str) -> String {
    let keep_selectors = emoji.contains('\u{200D}');
    let mut out = String::with_capacity(emoji.len() * 2);
    for c in emoji.chars() {
        if !keep_selectors && c == '\u{FE0F}' {
            continue;
        }
        if !out.is_empty() {
            out.push('-');
        }
        let _ = write!(&mut out, "{:x}", u32::from(c));
    }
    out
}

fn split(text: &str, is_emoji: fn(&str) -> bool) -> Vec<Segment<'_>> {
    if text.is_empty() {
        return Vec::new();
    }
    if !may_contain_emoji(text) {
        return vec![Segment::Text(text)];
    }
    let mut segments = Vec::new();
    let mut text_start = None;
    for (start, grapheme) in text.grapheme_indices(true) {
        if !is_emoji(grapheme) {
            text_start.get_or_insert(start);
            continue;
        }
        if let Some(text_start) = text_start.take() {
            segments.push(Segment::Text(&text[text_start..start]));
        }
        segments.push(Segment::Emoji(grapheme));
    }
    if let Some(text_start) = text_start {
        segments.push(Segment::Text(&text[text_start..]));
    }
    segments
}

fn is_fully_qualified(grapheme: &str) -> bool {
    emojis::get(grapheme).is_some_and(|emoji| emoji.as_str() == grapheme)
}

/// `MarkdownParserWasm.ts`: ™, ©, and ® stay text, and arrows and technical
/// symbols need U+FE0F, but dingbats such as ☺ and ❤ don't.
fn is_message_emoji(grapheme: &str) -> bool {
    let Some(first) = grapheme.chars().next() else {
        return false;
    };
    let symbol = matches!(first, '™' | '©' | '®');
    let needs_selector = matches!(
        first,
        '\u{2190}'..='\u{21FF}' | '\u{2300}'..='\u{23FF}' | '\u{2900}'..='\u{297F}'
    );
    emojis::get(grapheme).is_some()
        && !symbol
        && !(needs_selector && !grapheme.contains('\u{FE0F}'))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn single_emoji_are_one_segment() {
        for text in [
            "😳",
            "🍜",
            "🇯🇵",
            "👍🏽",
            "❤\u{FE0F}",
            "©\u{FE0F}",
            "👨\u{200D}👩\u{200D}👧",
            "🏳\u{FE0F}\u{200D}🌈",
            "1\u{FE0F}\u{20E3}",
        ] {
            assert_eq!(segments(text), [Segment::Emoji(text)], "{text:?}");
        }
    }

    #[test]
    fn text_default_characters_stay_text() {
        for text in ["©", "™", "↔", "☺", "❤", "0123456789", "#*"] {
            assert_eq!(segments(text), [Segment::Text(text)], "{text:?}");
        }
    }

    #[test]
    fn splits_mixed_text_around_emoji() {
        assert_eq!(
            segments("😳general"),
            [Segment::Emoji("😳"), Segment::Text("general")]
        );
        assert_eq!(
            segments("a🇯🇵b"),
            [Segment::Text("a"), Segment::Emoji("🇯🇵"), Segment::Text("b")]
        );
        assert_eq!(
            segments("🍜🍜"),
            [Segment::Emoji("🍜"), Segment::Emoji("🍜")]
        );
    }

    #[test]
    fn plain_text_is_one_segment() {
        assert_eq!(segments(""), []);
        assert_eq!(
            segments("general-chat © 2026"),
            [Segment::Text("general-chat © 2026")]
        );
    }

    #[test]
    fn messages_take_dingbats_without_a_selector() {
        assert_eq!(message_segments("☺"), [Segment::Emoji("☺")]);
        assert_eq!(message_segments("❤"), [Segment::Emoji("❤")]);
        assert_eq!(
            message_segments("test ☺\u{FE0F}"),
            [Segment::Text("test "), Segment::Emoji("☺\u{FE0F}")]
        );
        for text in ["©", "©\u{FE0F}", "™", "®", "↔", "0123456789"] {
            assert_eq!(message_segments(text), [Segment::Text(text)], "{text:?}");
        }
        assert_eq!(message_segments("↔\u{FE0F}"), [Segment::Emoji("↔\u{FE0F}")]);
    }

    #[test]
    fn codepoints_name_the_cdn_image() {
        assert_eq!(codepoints("😳"), "1f633");
        assert_eq!(codepoints("☺\u{FE0F}"), "263a");
        assert_eq!(codepoints("1\u{FE0F}\u{20E3}"), "31-20e3");
        assert_eq!(codepoints("👍🏽"), "1f44d-1f3fd");
        assert_eq!(codepoints("🏳\u{FE0F}\u{200D}🌈"), "1f3f3-fe0f-200d-1f308");
    }

    #[test]
    fn fast_path_never_misses_any_unicode_emoji() {
        for emoji in emojis::iter() {
            let candidates = std::iter::once(emoji.as_str()).chain(
                emoji
                    .skin_tones()
                    .into_iter()
                    .flatten()
                    .map(emojis::Emoji::as_str),
            );
            for s in candidates {
                if is_fully_qualified(s) || is_message_emoji(s) {
                    assert!(
                        may_contain_emoji(s),
                        "may_contain_emoji missed {s:?} ({:x?})",
                        s.chars().map(u32::from).collect::<Vec<_>>()
                    );
                }
                let stripped = s.replace('\u{FE0F}', "");
                if is_fully_qualified(&stripped) || is_message_emoji(&stripped) {
                    assert!(
                        may_contain_emoji(&stripped),
                        "may_contain_emoji missed stripped {stripped:?} ({:x?})",
                        stripped.chars().map(u32::from).collect::<Vec<_>>()
                    );
                }
            }
        }
    }

    #[test]
    fn fast_path_skips_mention_padding_and_non_emoji_scripts() {
        for text in [
            "general-chat",
            "\u{2005}\u{2060}@Ame\u{a0}Chan\u{2005} hello!",
            "café naïve résumé — “smart quotes”…",
            "日本語のメッセージ",
            "안녕하세요 반갑습니다",
            "Привет мир",
            "مرحبا بالعالم",
            "© 2026 Fluxer",
        ] {
            assert!(!may_contain_emoji(text), "unexpected trigger in {text:?}");
        }
    }
}
