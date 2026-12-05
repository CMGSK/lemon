use std::ops::Range;
use std::sync::Arc;

use gpui_kit::SharedString;

use crate::api;

const PADDING: char = '\u{2005}';
const WORD_JOINER: char = '\u{2060}';
const NO_BREAK_SPACE: char = '\u{00A0}';

const UNKNOWN_ROLE: &str = "@Unknown role";
const UNKNOWN_CHANNEL: &str = "#unknown-channel";

#[derive(Clone)]
pub struct Content {
    pub text: SharedString,
    /// Byte ranges of `text`, each one label with its padding.
    pub mentions: Arc<[Range<usize>]>,
}

enum Tag<'a> {
    User(&'a str),
    Role,
    Channel(&'a str),
    Everyone,
    Here,
}

impl Content {
    pub fn new(message: &api::Message) -> Self {
        let mut text = String::with_capacity(message.content.len());
        let mut mentions = Vec::new();
        let mut rest = message.content.as_str();
        while let Some(at) = rest.find(['<', '@']) {
            text.push_str(&rest[..at]);
            rest = &rest[at..];
            let Some((tag, len)) = parse(rest) else {
                text.push_str(&rest[..1]);
                rest = &rest[1..];
                continue;
            };
            let start = text.len();
            push_label(&mut text, &label(tag, message));
            mentions.push(start..text.len());
            rest = &rest[len..];
        }
        text.push_str(rest);
        Self {
            text: text.into(),
            mentions: mentions.into(),
        }
    }

    pub fn plain(text: SharedString) -> Self {
        Self {
            text,
            mentions: Arc::default(),
        }
    }
}

fn parse(text: &str) -> Option<(Tag<'_>, usize)> {
    for (keyword, tag) in [("@everyone", Tag::Everyone), ("@here", Tag::Here)] {
        if text.starts_with(keyword) {
            return Some((tag, keyword.len()));
        }
    }
    let inner = text.strip_prefix('<')?;
    let inner = &inner[..inner.find('>')?];
    let (tag, id) = if let Some(id) = inner.strip_prefix("@&") {
        (Tag::Role, id)
    } else if let Some(id) = inner.strip_prefix("@!").or_else(|| inner.strip_prefix('@')) {
        (Tag::User(id), id)
    } else {
        let id = inner.strip_prefix('#')?;
        (Tag::Channel(id), id)
    };
    let snowflake = !id.is_empty() && id.bytes().all(|byte| byte.is_ascii_digit());
    snowflake.then_some((tag, inner.len() + 2))
}

fn label(tag: Tag<'_>, message: &api::Message) -> String {
    match tag {
        Tag::User(id) => {
            let mut users = message
                .mentions
                .iter()
                .chain(message.users.iter().flatten());
            match users.find(|user| user.id.as_str() == id) {
                Some(user) => format!("@{}", user.display_name()),
                None => format!("@{id}"),
            }
        }
        Tag::Role => UNKNOWN_ROLE.to_owned(),
        Tag::Channel(id) => message
            .mention_channels
            .iter()
            .flatten()
            .find(|channel| channel.id.as_str() == id)
            .map_or_else(
                || UNKNOWN_CHANNEL.to_owned(),
                |channel| format!("#{}", channel.name),
            ),
        Tag::Everyone => "@everyone".to_owned(),
        Tag::Here => "@here".to_owned(),
    }
}

fn push_label(text: &mut String, label: &str) {
    text.push(PADDING);
    text.push(WORD_JOINER);
    text.extend(
        label
            .chars()
            .map(|c| if c.is_whitespace() { NO_BREAK_SPACE } else { c }),
    );
    text.push(PADDING);
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    fn content(content: &str) -> Content {
        let message: api::Message = serde_json::from_value(json!({
            "id": "1", "channel_id": "5", "type": 0, "content": content,
            "timestamp": "2026-01-01T10:00:00Z",
            "author": {"id": "2", "username": "kit"},
            "mentions": [{"id": "7", "username": "ame", "global_name": "Ame Chan"}],
            "users": [{"id": "8", "username": "calvo"}],
            "mention_channels": [{"id": "30", "name": "general", "type": 0}],
            "mention_roles": [], "mention_everyone": false,
        }))
        .expect("message");
        Content::new(&message)
    }

    fn labels(content: &Content) -> Vec<String> {
        content
            .mentions
            .iter()
            .map(|range| {
                content.text[range.clone()]
                    .chars()
                    .filter(|&c| c != PADDING && c != WORD_JOINER)
                    .map(|c| if c == NO_BREAK_SPACE { ' ' } else { c })
                    .collect()
            })
            .collect()
    }

    #[test]
    fn labels_users_by_display_name() {
        let content = content("hi <@7> and <@!8>, apruebasela");
        assert_eq!(labels(&content), ["@Ame Chan", "@calvo"]);
        assert!(content.text.starts_with("hi \u{2005}"));
        assert!(content.text.ends_with("\u{2005}, apruebasela"));
        assert!(!content.text.contains('<'));
    }

    #[test]
    fn labels_never_break_inside() {
        let content = content("<@7>");
        assert_eq!(
            content.text.as_ref(),
            "\u{2005}\u{2060}@Ame\u{a0}Chan\u{2005}"
        );
        assert_eq!(content.mentions.len(), 1);
        assert_eq!(content.mentions[0], 0..content.text.len());
    }

    #[test]
    fn falls_back_for_what_it_cannot_resolve() {
        let content = content("<@99> <@&5> <#30> <#31> @everyone @here");
        assert_eq!(
            labels(&content),
            [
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
    fn leaves_other_angle_brackets_and_at_signs_alone() {
        for text in [
            "a < b > c",
            "<@>",
            "<@abc>",
            "<@7",
            "mail@host",
            "<:emoji:12>",
        ] {
            let content = content(text);
            assert_eq!(content.text.as_ref(), text);
            assert!(content.mentions.is_empty());
        }
    }
}
