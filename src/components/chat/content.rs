use super::mention::{Names, mention};
use crate::guild_roles::Roles;
use crate::markup::document::Mentioned;
use crate::markup::{Document, Reader, Rich, inline_with};

/// A message's text as it reads: its markdown rendered, mentions as labels,
/// links clickable.
pub fn content(source: &str, names: &Names, roles: &Roles) -> Document {
    let name = |tag: &str| named(tag, names, roles);
    Document::new(
        source,
        &Reader {
            mention: &name,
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

#[cfg(test)]
mod tests {
    use super::super::mention::tests::{message, unpadded};
    use super::*;
    use crate::markup::{Rich, Span, SpanKind};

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
        for text in [
            "a < b > c",
            "<@abc>",
            "mail@host",
            "<:emoji:12>",
            "nohttps://a.test",
        ] {
            let rich = sent(text);
            assert_eq!(rich.text.as_ref(), text);
            assert!(rich.spans.is_empty(), "{text}");
        }
    }
}
