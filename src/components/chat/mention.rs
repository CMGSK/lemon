use crate::api;
use crate::guild_roles::Roles;

const PADDING: char = '\u{2005}';
const WORD_JOINER: char = '\u{2060}';
const NO_BREAK_SPACE: char = '\u{00A0}';

const UNKNOWN_ROLE: &str = "@Unknown role";
const UNKNOWN_CHANNEL: &str = "#unknown-channel";

enum Tag<'a> {
    User(&'a str),
    Role(&'a str),
    Channel(&'a str),
    Everyone,
    Here,
}

#[derive(Debug, PartialEq, Eq)]
pub struct Mention {
    pub label: String,
    pub len: usize,
    pub color: Option<u32>,
}

/// The mention `text` starts with: the label to show, padded for its pill,
/// and how much of `text` it replaces.
pub fn mention(text: &str, message: &api::Message, roles: &Roles) -> Option<Mention> {
    let (tag, len) = parse(text)?;
    let (text, color) = label(tag, message, roles);

    Some(Mention {
        label: padded(&text),
        len,
        color,
    })
}

fn parse(text: &str) -> Option<(Tag<'_>, usize)> {
    for (keyword, tag) in [("@everyone", Tag::Everyone), ("@here", Tag::Here)] {
        if text.starts_with(keyword) {
            return Some((tag, keyword.len()));
        }
    }
    let inner = text.strip_prefix('<')?;
    // A valid snowflake mention (`<@&12345678901234567890>`) is at most 24
    // bytes between `<` and `>`; cap the scan to avoid O(N^2) on unmatched `<`.
    let close = inner.bytes().take(24).position(|byte| byte == b'>')?;
    let inner = &inner[..close];
    let (tag, id) = if let Some(id) = inner.strip_prefix("@&") {
        (Tag::Role(id), id)
    } else if let Some(id) = inner.strip_prefix("@!").or_else(|| inner.strip_prefix('@')) {
        (Tag::User(id), id)
    } else {
        let id = inner.strip_prefix('#')?;
        (Tag::Channel(id), id)
    };
    let snowflake = !id.is_empty() && id.bytes().all(|byte| byte.is_ascii_digit());
    snowflake.then_some((tag, inner.len() + 2))
}

fn label(tag: Tag<'_>, message: &api::Message, roles: &Roles) -> (String, Option<u32>) {
    match tag {
        Tag::User(id) => {
            let mut users = message
                .mentions
                .iter()
                .chain(message.users.iter().flatten());
            match users.find(|user| user.id.as_str() == id) {
                Some(user) => (format!("@{}", user.display_name()), None),
                None => (format!("@{id}"), None),
            }
        }
        Tag::Role(id) => roles.get(id).map_or_else(
            || (UNKNOWN_ROLE.to_owned(), None),
            |role| {
                (
                    format!("@{}", role.name),
                    (role.color != 0).then_some(role.color),
                )
            },
        ),
        Tag::Channel(id) => (
            message
                .mention_channels
                .iter()
                .flatten()
                .find(|channel| channel.id.as_str() == id)
                .map_or_else(
                    || UNKNOWN_CHANNEL.to_owned(),
                    |channel| format!("#{}", channel.name),
                ),
            None,
        ),
        Tag::Everyone => ("@everyone".to_owned(), None),
        Tag::Here => ("@here".to_owned(), None),
    }
}

fn padded(label: &str) -> String {
    let mut text = String::with_capacity(label.len() + 12);
    text.push(PADDING);
    text.push(WORD_JOINER);
    text.extend(
        label
            .chars()
            .map(|c| if c.is_whitespace() { NO_BREAK_SPACE } else { c }),
    );
    text.push(PADDING);
    text
}

#[cfg(test)]
pub(super) mod tests {
    use serde_json::json;

    use super::*;

    pub fn message(content: &str) -> api::Message {
        serde_json::from_value(json!({
            "id": "1", "channel_id": "5", "type": 0, "content": content,
            "timestamp": "2026-01-01T10:00:00Z",
            "author": {"id": "2", "username": "kit"},
            "mentions": [{"id": "7", "username": "ame", "global_name": "Ame Chan"}],
            "users": [{"id": "8", "username": "calvo"}],
            "mention_channels": [{"id": "30", "name": "general", "type": 0}],
            "mention_roles": [], "mention_everyone": false,
        }))
        .expect("message")
    }

    /// A label as it reads, without the padding that shapes its pill.
    pub fn unpadded(label: &str) -> String {
        label
            .chars()
            .filter(|&c| c != PADDING && c != WORD_JOINER)
            .map(|c| if c == NO_BREAK_SPACE { ' ' } else { c })
            .collect()
    }

    fn label_of(text: &str) -> Option<(String, usize)> {
        mention(text, &message(text), &Roles::default()).map(|m| (unpadded(&m.label), m.len))
    }

    #[test]
    fn labels_never_break_inside() {
        assert_eq!(
            mention("<@7>!", &message(""), &Roles::default()),
            Some(Mention {
                label: "\u{2005}\u{2060}@Ame\u{a0}Chan\u{2005}".to_owned(),
                len: 4,
                color: None,
            })
        );
    }

    #[test]
    fn falls_back_for_what_it_cannot_resolve() {
        let labels: Vec<_> = [
            "<@!8>",
            "<@99>",
            "<@&5>",
            "<#30>",
            "<#31>",
            "@everyone",
            "@here",
        ]
        .into_iter()
        .map(|text| label_of(text).expect("mention").0)
        .collect();
        assert_eq!(
            labels,
            [
                "@calvo",
                "@99",
                UNKNOWN_ROLE,
                "#general",
                UNKNOWN_CHANNEL,
                "@everyone",
                "@here"
            ]
        );
    }

    #[test]
    fn labels_roles_by_name() {
        let guild = serde_json::from_value(json!("1")).expect("guild");
        let roles = Roles::new(
            &guild,
            vec![
                serde_json::from_value(
                    json!({"id": "5", "name": "mods", "color": 0, "position": 1}),
                )
                .expect("role"),
                serde_json::from_value(
                    json!({"id": "6", "name": "admins", "color": 0xe74c3c, "position": 2}),
                )
                .expect("role"),
            ],
        );
        let mods = mention("<@&5> hi", &message(""), &roles).expect("mention");
        assert_eq!(
            (unpadded(&mods.label), mods.len, mods.color),
            ("@mods".to_owned(), 5, None)
        );

        let admins = mention("<@&6> hi", &message(""), &roles).expect("mention");
        assert_eq!(
            (unpadded(&admins.label), admins.len, admins.color),
            ("@admins".to_owned(), 5, Some(0xe74c3c))
        );
    }

    #[test]
    fn only_tags_with_snowflakes_are_mentions() {
        for text in [
            "< b >",
            "<@>",
            "<@abc>",
            "<@7",
            "@host",
            "<:emoji:12>",
            "<https://a.test>",
        ] {
            assert_eq!(label_of(text), None, "{text}");
        }
    }
}
