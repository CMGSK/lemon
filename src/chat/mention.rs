use gpui_kit::SharedString;

use crate::members::guild_roles::Roles;

use fluxer_model::{ChannelId, RoleId, UserId};

const PADDING: char = '\u{2005}';
const WORD_JOINER: char = '\u{2060}';
const NO_BREAK_SPACE: char = '\u{00A0}';

const UNKNOWN_ROLE: &str = "@Unknown role";
const UNKNOWN_CHANNEL: &str = "#unknown-channel";

enum Tag {
    User(UserId),
    Role(RoleId),
    Channel(ChannelId),
    Everyone,
    Here,
}

#[derive(Debug, PartialEq, Eq)]
pub struct Mention {
    pub label: String,
    pub len: usize,
    pub color: Option<u32>,
}

/// A user a draft mentions, named as its pill reads.
#[derive(Clone, Debug, PartialEq)]
pub struct Named {
    pub id: UserId,
    pub name: SharedString,
}

impl Named {
    /// The user a composer pill stands for: its `<@id>` wire text, and its
    /// `@name` label.
    pub fn pill(wire: &str, label: &str) -> Option<Self> {
        let (Tag::User(id), len) = parse(wire)? else {
            return None;
        };
        (len == wire.len()).then(|| Self {
            id,
            name: label.strip_prefix('@').unwrap_or(label).to_owned().into(),
        })
    }
}

/// The users and channels a text's tags can name, by id.
pub struct Names<'a> {
    users: Vec<(UserId, &'a str)>,
    channels: Vec<(ChannelId, &'a str)>,
}

impl<'a> Names<'a> {
    /// What a sent message names: the server lists who and what its tags
    /// stand for.
    pub fn sent(message: &'a fluxer_model::Message) -> Self {
        Self {
            users: message
                .mentions
                .iter()
                .chain(message.users.iter().flatten())
                .map(|user| (user.id, user.display_name()))
                .collect(),
            channels: message
                .mention_channels
                .iter()
                .flatten()
                .map(|channel| (channel.id, channel.name.as_str()))
                .collect(),
        }
    }

    /// What a draft names: the users its pills stood for, so it reads the
    /// same before the server answers.
    pub fn drafted(users: &'a [Named]) -> Self {
        Self {
            users: users
                .iter()
                .map(|user| (user.id, user.name.as_ref()))
                .collect(),
            channels: Vec::new(),
        }
    }

    fn user(&self, id: UserId) -> Option<&'a str> {
        find(&self.users, id)
    }

    fn channel(&self, id: ChannelId) -> Option<&'a str> {
        find(&self.channels, id)
    }
}

fn find<'a, Id: PartialEq>(names: &[(Id, &'a str)], id: Id) -> Option<&'a str> {
    names
        .iter()
        .find(|(known, _)| *known == id)
        .map(|(_, name)| *name)
}

/// The mention `text` starts with: the label to show, padded for its pill,
/// and how much of `text` it replaces.
pub fn mention(text: &str, names: &Names, roles: &Roles) -> Option<Mention> {
    let (tag, len) = parse(text)?;
    let (text, color) = label(tag, names, roles);

    Some(Mention {
        label: padded(&text),
        len,
        color,
    })
}

fn parse(text: &str) -> Option<(Tag, usize)> {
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
        (id.parse().ok().map(Tag::Role), id)
    } else if let Some(id) = inner.strip_prefix("@!").or_else(|| inner.strip_prefix('@')) {
        (id.parse().ok().map(Tag::User), id)
    } else {
        let id = inner.strip_prefix('#')?;
        (id.parse().ok().map(Tag::Channel), id)
    };
    let snowflake = !id.is_empty() && id.bytes().all(|byte| byte.is_ascii_digit());
    Some((tag.filter(|_| snowflake)?, inner.len() + 2))
}

fn label(tag: Tag, names: &Names, roles: &Roles) -> (String, Option<u32>) {
    match tag {
        Tag::User(id) => match names.user(id) {
            Some(name) => (format!("@{name}"), None),
            None => (format!("@{id}"), None),
        },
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
            names
                .channel(id)
                .map_or_else(|| UNKNOWN_CHANNEL.to_owned(), |name| format!("#{name}")),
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

    pub fn message(content: &str) -> fluxer_model::Message {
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
        mention(text, &Names::sent(&message(text)), &Roles::default())
            .map(|m| (unpadded(&m.label), m.len))
    }

    #[test]
    fn labels_never_break_inside() {
        assert_eq!(
            mention("<@7>!", &Names::sent(&message("")), &Roles::default()),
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
        let msg = message("");
        let names = Names::sent(&msg);
        let mods = mention("<@&5> hi", &names, &roles).expect("mention");
        assert_eq!(
            (unpadded(&mods.label), mods.len, mods.color),
            ("@mods".to_owned(), 5, None)
        );

        let admins = mention("<@&6> hi", &names, &roles).expect("mention");
        assert_eq!(
            (unpadded(&admins.label), admins.len, admins.color),
            ("@admins".to_owned(), 5, Some(0xe74c3c))
        );
    }

    #[test]
    fn user_pills_name_their_user() {
        assert_eq!(
            Named::pill("<@7>", "@Ami"),
            Some(Named {
                id: UserId::new(7),
                name: "Ami".into(),
            })
        );
        for wire in ["<@&9>", "@everyone", "<@7> hi"] {
            assert_eq!(Named::pill(wire, "@x"), None, "{wire}");
        }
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
