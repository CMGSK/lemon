use super::mention::{Names, mention};
use crate::members::guild_roles::Roles;
use lemon_components::markup::document::Mentioned;
use lemon_components::markup::{Document, Reader, Rich, inline_with};

/// A message's text as it reads: its markdown rendered, mentions as labels,
/// links clickable.
pub fn content(source: &str, names: &Names, roles: &Roles) -> Document {
    let name = |tag: &str| named(tag, names, roles);
    Document::new(
        source,
        &Reader {
            mention: &name,
            custom_emoji: true,
            ..Reader::local()
        },
    )
}

/// The same for one line, with no blocks: block markup stays as written.
pub fn inline_content(source: &str, names: &Names, roles: &Roles) -> Rich {
    let name = |tag: &str| named(tag, names, roles);
    inline_with(
        source,
        &Reader {
            mention: &name,
            ..Reader::local()
        },
    )
}

fn named(tag: &str, names: &Names, roles: &Roles) -> Option<Mentioned> {
    mention(tag, names, roles)
        .filter(|found| found.len == tag.len())
        .map(|found| (found.label, found.color))
}

/// Serializes approved shortcodes to native emoji tags while keeping
/// code, escaped punctuation and link targets as entered.
pub(super) fn expand_emotes(source: &str, emojis: &[fluxer_model::GuildEmoji]) -> String {
    use lemon_components::markup::markdown::{Block, Inline, parse};

    fn visits_inlines(nodes: &[Inline], visitor: &mut impl FnMut(&std::ops::Range<usize>)) {
        for node in nodes {
            match node {
                Inline::CustomEmoji { span, id: None, .. } => visitor(span),
                Inline::Format(format) => visits_inlines(&format.children, visitor),
                Inline::Link { label, .. } => visits_inlines(label, visitor),
                _ => {}
            }
        }
    }

    fn visits_blocks(blocks: &[Block], visitor: &mut impl FnMut(&std::ops::Range<usize>)) {
        for block in blocks {
            match block {
                Block::Paragraph(nodes)
                | Block::Heading { content: nodes, .. }
                | Block::Subtext { content: nodes, .. } => visits_inlines(nodes, visitor),
                Block::Quote { blocks, .. }
                | Block::Alert { blocks, .. }
                | Block::Spoiler { blocks, .. } => visits_blocks(blocks, visitor),
                Block::List { items, .. } => {
                    for item in items {
                        visits_blocks(&item.blocks, visitor);
                    }
                }
                Block::Table(table) => {
                    for cell in table.header.iter().chain(table.rows.iter().flatten()) {
                        visits_inlines(cell, visitor);
                    }
                }
                Block::Blank(_) | Block::Code(_) => {}
            }
        }
    }

    if emojis.is_empty() || !source.contains(':') {
        return source.to_owned();
    }
    let mut expanded = String::new();
    let mut at = 0;
    visits_blocks(&parse(source), &mut |span| {
        let name = &source[span.start + 1..span.end - 1];
        if let Some(emoji) = emojis.iter().find(|emoji| emoji.name == name) {
            expanded.push_str(&source[at..span.start]);
            expanded.push_str(&emoji.tag());
            at = span.end;
        }
    });
    expanded.push_str(&source[at..]);
    expanded
}

#[cfg(test)]
mod tests {
    use super::super::mention::tests::{message, unpadded};
    use super::*;
    use lemon_components::markup::{Rich, Span, SpanKind};

    fn spans(rich: &Rich) -> Vec<(String, SpanKind)> {
        rich.spans
            .iter()
            .map(|Span { range, kind }| (unpadded(&rich.text[range.clone()]), kind.clone()))
            .collect()
    }

    fn sent(text: &str) -> Rich {
        let message = message(text);
        content(&message.content, &Names::sent(&message), &Roles::default())
            .paragraph()
            .expect("one paragraph")
            .clone()
    }

    fn link(url: &str) -> SpanKind {
        SpanKind::Link(url.to_owned().into())
    }

    #[test]
    fn sends_only_approved_shortcodes_as_native_emoji() {
        let emotes = [fluxer_model::GuildEmoji {
            id: "42".into(),
            name: "cat_JAM".into(),
            animated: true,
            user: None,
        }];
        let source = "> :cat_JAM: **:cat_JAM:** :else:\n\n`:cat_JAM:` \\:cat_JAM: \\<:cat_JAM:123> https://example.test/:cat_JAM:\n\n```\n:cat_JAM:\n```";
        assert_eq!(
            expand_emotes(source, &emotes),
            "> <a:cat_JAM:42> **<a:cat_JAM:42>** :else:\n\n`:cat_JAM:` \\:cat_JAM: \\<:cat_JAM:123> https://example.test/:cat_JAM:\n\n```\n:cat_JAM:\n```",
        );
        assert_eq!(expand_emotes(":cat_JAM:", &[]), ":cat_JAM:");
    }

    #[test]
    fn marks_native_emoji_and_shortcodes_outside_inline_code() {
        let rich = sent("<a:cat_JAM:42> :cat_JAM: `<:cat_JAM:42>`");
        assert_eq!(
            spans(&rich),
            [
                (
                    "<a:cat_JAM:42>".to_owned(),
                    SpanKind::CustomEmoji {
                        id: Some(42),
                        animated: true
                    }
                ),
                (
                    ":cat_JAM:".to_owned(),
                    SpanKind::CustomEmoji {
                        id: None,
                        animated: false
                    }
                ),
                ("<:cat_JAM:42>".to_owned(), SpanKind::Code),
            ]
        );
    }

    #[test]
    fn labels_users_by_display_name() {
        let rich = sent("hi <@7> and <@!8>, apruebasela");

        assert_eq!(
            spans(&rich),
            [
                ("@Ame Chan".to_owned(), SpanKind::Mention(None)),
                ("@calvo".to_owned(), SpanKind::Mention(None)),
            ]
        );
        assert!(rich.text.starts_with("hi \u{2005}"));
        assert!(rich.text.ends_with("\u{2005}, apruebasela"));
        assert!(!rich.text.contains('<'));
    }

    #[test]
    fn urls_in_text_become_links() {
        let rich =
            sent("<@7> look (https://a.test/x), <https://b.test> and [docs](https://c.test/d)!");

        assert_eq!(
            unpadded(&rich.text),
            "@Ame Chan look (https://a.test/x), https://b.test and docs!"
        );
        assert_eq!(
            spans(&rich),
            [
                ("@Ame Chan".to_owned(), SpanKind::Mention(None)),
                ("https://a.test/x".to_owned(), link("https://a.test/x")),
                ("https://b.test".to_owned(), link("https://b.test")),
                ("docs".to_owned(), link("https://c.test/d")),
            ]
        );
    }

    #[test]
    fn renders_markdown_around_mentions() {
        let rich = sent("**hey <@7>** ~~old~~");

        assert_eq!(unpadded(&rich.text), "hey @Ame Chan old");
        assert_eq!(
            spans(&rich),
            [
                ("hey @Ame Chan".to_owned(), SpanKind::Bold),
                ("@Ame Chan".to_owned(), SpanKind::Mention(None)),
                ("old".to_owned(), SpanKind::Strike),
            ]
        );
    }

    #[test]
    fn leaves_other_text_as_written() {
        for text in ["a < b > c", "<@abc>", "mail@host", "nohttps://a.test"] {
            let rich = sent(text);
            assert_eq!(rich.text.as_ref(), text);
            assert!(rich.spans.is_empty(), "{text}");
        }
    }
}
