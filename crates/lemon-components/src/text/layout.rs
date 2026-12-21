use crate::emoji::Segment;

const MAX_JUMBO_EMOJI: usize = 30;

const WORD_JOINER: char = '\u{2060}';

pub const SPACES: [char; 6] = [
    '\u{2003}', '\u{2002}', '\u{2004}', '\u{2005}', '\u{2006}', '\u{200A}',
];

pub const SPACE_STRS: [&str; 6] = [
    "\u{2003}", "\u{2002}", "\u{2004}", "\u{2005}", "\u{2006}", "\u{200A}",
];

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Sizing {
    Text,
    Message,
    Jumbo,
}

impl Sizing {
    pub fn message(segments: &[Segment]) -> Self {
        let mut emoji = 0;
        for segment in segments {
            match segment {
                Segment::Emoji(_) => emoji += 1,
                Segment::Text(text) if text.trim().is_empty() => {}
                Segment::Text(_) => return Self::Message,
            }
        }
        if (1..=MAX_JUMBO_EMOJI).contains(&emoji) {
            Self::Jumbo
        } else {
            Self::Message
        }
    }
}

pub struct TextMetrics {
    pub font_size: f32,
    pub line_height: f32,
    pub ascent: f32,
    pub descent: f32,
    pub rem: f32,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct EmojiLayout {
    pub size: f32,
    pub drop: f32,
    pub line_height: f32,
    pub lift: f32,
}

impl EmojiLayout {
    pub fn new(sizing: Sizing, text: &TextMetrics) -> Self {
        let size = match sizing {
            Sizing::Text => {
                return Self {
                    size: text.font_size,
                    drop: 0.0,
                    line_height: text.line_height,
                    lift: 0.0,
                };
            }
            Sizing::Message => text.font_size * 1.5,
            Sizing::Jumbo => text.rem * 3.0,
        };
        let drop = text.font_size * 0.4;
        let box_top = drop - size;
        let strut_top = -((text.line_height - text.ascent - text.descent) / 2.0 + text.ascent);
        let above = (strut_top - box_top).max(0.0);
        let below = (box_top + size - (strut_top + text.line_height)).max(0.0);
        Self {
            size,
            drop,
            line_height: text.line_height + above + below,
            lift: (below - above) / 2.0,
        }
    }
}

pub fn push_placeholder(out: &mut String, width: f32, spaces: &[(char, f32)]) -> Option<char> {
    let slack = spaces
        .iter()
        .filter(|(_, w)| *w > 0.0)
        .map(|(_, w)| w * 0.5)
        .reduce(f32::min)?;
    let mut remaining = width;
    let mut last = None;
    while let Some(&(space, space_width)) = spaces
        .iter()
        .find(|(_, w)| *w > 0.0 && *w <= remaining + slack)
    {
        if last.is_some() {
            out.push(WORD_JOINER);
        }
        out.push(space);
        last = Some(space);
        remaining -= space_width;
    }
    last
}

#[cfg(test)]
pub fn placeholder(width: f32, spaces: &[(char, f32)]) -> String {
    let mut out = String::new();
    push_placeholder(&mut out, width, spaces);
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    const EM: f32 = 16.0;

    fn spaces() -> Vec<(char, f32)> {
        SPACES
            .into_iter()
            .zip([1.0, 0.5, 1.0 / 3.0, 0.25, 1.0 / 6.0, 0.1])
            .map(|(space, em)| (space, em * EM))
            .collect()
    }

    fn width(placeholder: &str) -> f32 {
        let widths = spaces();
        placeholder
            .chars()
            .filter_map(|c| widths.iter().find(|(space, _)| *space == c))
            .map(|(_, w)| w)
            .sum()
    }

    #[test]
    fn placeholders_match_emoji_widths_without_break_opportunities() {
        for target in [1.245 * EM, 1.5 * EM, 48.0, 3.43 * EM] {
            let placeholder = placeholder(target, &spaces());
            assert!(
                (width(&placeholder) - target).abs() <= 0.05 * EM,
                "{target}: {placeholder:?}"
            );
            let spaces: Vec<_> = placeholder.split(WORD_JOINER).collect();
            assert!(spaces.iter().all(|space| space.chars().count() == 1));
        }
        assert_eq!(placeholder(20.0, &[(' ', 0.0)]), "");
    }

    #[test]
    fn jumbo_only_for_emoji_and_whitespace() {
        use Segment::{Emoji, Text};
        assert_eq!(Sizing::message(&[Emoji("😳")]), Sizing::Jumbo);
        assert_eq!(
            Sizing::message(&[Emoji("😳"), Text(" "), Emoji("🍜")]),
            Sizing::Jumbo
        );
        assert_eq!(
            Sizing::message(&[Text("test "), Emoji("☺️")]),
            Sizing::Message
        );
        assert_eq!(Sizing::message(&[Text("  ")]), Sizing::Message);
        assert_eq!(Sizing::message(&[Emoji("😳"); 31]), Sizing::Message);
    }

    fn text() -> TextMetrics {
        TextMetrics {
            font_size: EM,
            line_height: 20.0,
            ascent: EM,
            descent: EM / 4.0,
            rem: EM,
        }
    }

    #[test]
    fn text_emoji_take_the_text_size_and_line() {
        let layout = EmojiLayout::new(Sizing::Text, &text());
        assert_eq!(layout.size, EM);
        assert_eq!(
            (layout.drop, layout.line_height, layout.lift),
            (0.0, 20.0, 0.0)
        );
    }

    #[test]
    fn message_emoji_sit_on_a_sunk_bottom_edge() {
        let layout = EmojiLayout::new(Sizing::Message, &text());
        assert_eq!(layout.size, 24.0);
        assert!((layout.drop - 6.4).abs() < 1e-4);
        assert!((layout.line_height - 24.0).abs() < 1e-4);
        assert!((layout.lift - 0.4).abs() < 1e-4);
    }

    #[test]
    fn jumbo_emoji_are_three_rem() {
        let layout = EmojiLayout::new(Sizing::Jumbo, &text());
        assert_eq!(layout.size, 48.0);
        assert!((layout.drop - 6.4).abs() < 1e-4);
        assert!((layout.line_height - 48.0).abs() < 1e-4);
        assert!((layout.lift + 11.6).abs() < 1e-4);
    }
}
