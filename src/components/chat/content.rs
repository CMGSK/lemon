use super::mention::mention;
use crate::api;
use crate::guild_roles::Roles;
use crate::markup::{Rich, RichBuilder, SpanKind, link};

/// A message's text as it reads: mentions as labels, links clickable.
pub fn content(message: &api::Message, roles: &Roles) -> Rich {
    let source = message.content.as_str();
    let mut out = RichBuilder::default();
    let mut index = 0;
    let mut previous: Option<char> = None;
    while let Some(c) = source[index..].chars().next() {
        let rest = &source[index..];
        let consumed = match c {
            '<' | '@' => mention_at(rest, message, roles, &mut out)
                .or_else(|| (c == '<').then(|| angle_at(rest, &mut out)).flatten()),
            '[' => masked_at(rest, &mut out),
            'h' if !previous.is_some_and(char::is_alphanumeric) => {
                bare_at(rest, previous, &mut out)
            }
            _ => None,
        };
        let consumed = consumed.unwrap_or_else(|| {
            out.push(c);
            c.len_utf8()
        });
        previous = source[..index + consumed].chars().next_back();
        index += consumed;
    }
    out.finish()
}

fn mention_at(
    rest: &str,
    message: &api::Message,
    roles: &Roles,
    out: &mut RichBuilder,
) -> Option<usize> {
    let found = mention(rest, message, roles)?;
    let start = out.len();
    out.push_str(&found.label);
    out.span(start, SpanKind::Mention(found.color));
    Some(found.len)
}

fn angle_at(rest: &str, out: &mut RichBuilder) -> Option<usize> {
    let (url, len) = link::angle(rest)?;
    out.link(&rest[url.clone()], &rest[url]);
    Some(len)
}

fn masked_at(rest: &str, out: &mut RichBuilder) -> Option<usize> {
    let masked = link::masked(rest)?;
    out.link(&rest[masked.label], &rest[masked.url]);
    Some(masked.len)
}

fn bare_at(rest: &str, before: Option<char>, out: &mut RichBuilder) -> Option<usize> {
    let len = link::bare(rest, before)?;
    out.link(&rest[..len], &rest[..len]);
    Some(len)
}

#[cfg(test)]
mod tests {
    use super::super::mention::tests::{message, unpadded};
    use super::*;
    use crate::markup::Span;

    fn spans(rich: &Rich) -> Vec<(String, SpanKind)> {
        rich.spans
            .iter()
            .map(|Span { range, kind }| (unpadded(&rich.text[range.clone()]), kind.clone()))
            .collect()
    }

    fn link(url: &str) -> SpanKind {
        SpanKind::Link(url.to_owned().into())
    }

    #[test]
    fn labels_users_by_display_name() {
        let rich = content(
            &message("hi <@7> and <@!8>, apruebasela"),
            &Roles::default(),
        );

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
        let rich = content(
            &message(
                "<@7> look (https://a.test/x), <https://b.test> and [docs](https://c.test/d)!",
            ),
            &Roles::default(),
        );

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
    fn leaves_other_text_as_written() {
        for text in [
            "a < b > c",
            "<@abc>",
            "mail@host",
            "<:emoji:12>",
            "**not bold** in messages",
            "nohttps://a.test",
        ] {
            let rich = content(&message(text), &Roles::default());
            assert_eq!(rich.text.as_ref(), text);
            assert!(rich.spans.is_empty(), "{text}");
        }
    }
}
