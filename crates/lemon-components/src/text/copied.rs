use std::ops::Range;

use super::paint::Placed;

const PILL_PADDING: char = '\u{2005}';
const WORD_JOINER: char = '\u{2060}';
const NO_BREAK_SPACE: char = '\u{00A0}';

pub fn copied(content: &str, placed: &[Placed], range: Range<usize>) -> String {
    let mut out = String::with_capacity(range.len());
    let mut at = range.start;
    for emoji in placed {
        let end = end_of(content, emoji);
        if end <= range.start || emoji.start >= range.end {
            continue;
        }
        if emoji.start > at {
            push_read(&mut out, &content[at..emoji.start]);
        }
        out.push_str(&emoji.emoji);
        at = at.max(end);
    }
    if at < range.end {
        push_read(&mut out, &content[at..range.end]);
    }
    out
}

fn end_of(content: &str, emoji: &Placed) -> usize {
    emoji.last
        + content[emoji.last..]
            .chars()
            .next()
            .map_or(0, char::len_utf8)
}

fn push_read(out: &mut String, text: &str) {
    out.extend(text.chars().filter_map(|c| match c {
        PILL_PADDING | WORD_JOINER => None,
        NO_BREAK_SPACE => Some(' '),
        c => Some(c),
    }));
}

#[cfg(test)]
mod tests {
    use super::super::paint::{Draw, Placed};
    use super::copied;

    const MENTION: &str = "\u{2005}\u{2060}@Ame\u{00A0}Chan\u{2005}";
    const SPACES: &str = "\u{2003}\u{2060}\u{2003}";

    fn laid_out() -> (String, Vec<Placed>) {
        let content = format!("hi {MENTION} ok {SPACES}!");
        let start = content.find(SPACES).unwrap();
        let last = start + SPACES.len() - '\u{2003}'.len_utf8();
        let lemon = Placed {
            emoji: "🍋".into(),
            draw: Draw::Image,
            start,
            last,
        };
        (content, vec![lemon])
    }

    #[test]
    fn copies_what_the_reader_sees() {
        let (content, placed) = laid_out();
        assert_eq!(
            copied(&content, &placed, 0..content.len()),
            "hi @Ame Chan ok 🍋!"
        );
    }

    #[test]
    fn a_selection_that_ends_inside_an_emoji_takes_it_whole() {
        let (content, placed) = laid_out();
        let inside = placed[0].start + '\u{2003}'.len_utf8();
        assert_eq!(copied(&content, &placed, 0..inside), "hi @Ame Chan ok 🍋");
        assert_eq!(copied(&content, &placed, inside..content.len()), "🍋!");
    }

    #[test]
    fn plain_text_copies_as_it_is() {
        assert_eq!(copied("yo juraria", &[], 3..10), "juraria");
    }
}
