use gpui_kit::SharedString;
use gpui_kit::component::input::InlineToken;

use crate::api::{GuildMember, GuildRole, Media, UserId};
use crate::components::presence::Presence;
use crate::components::user_avatar::AvatarSource;

/// Someone a message can mention from the composer.
#[derive(Clone)]
pub enum MentionTarget {
    User {
        id: UserId,
        name: SharedString,
        username: SharedString,
        avatar: Option<AvatarSource>,
        presence: Presence,
    },
    Role {
        id: String,
        name: SharedString,
        color: u32,
    },
    Everyone,
    Here,
}

/// The groups the picker lists, in the order it lists them.
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum MentionSection {
    Members,
    Everyone,
    Roles,
}

impl MentionTarget {
    pub fn member(member: &GuildMember, media: &Media) -> Self {
        Self::User {
            id: member.user.id.clone(),
            name: member.display_name().to_owned().into(),
            username: member.user.username.clone().into(),
            avatar: media.avatar(&member.user).map(Into::into),
            presence: Presence::of(member),
        }
    }

    pub fn role(role: &GuildRole) -> Self {
        Self::Role {
            id: role.id.clone(),
            name: role.name.clone().into(),
            color: role.color,
        }
    }

    pub fn section(&self) -> MentionSection {
        match self {
            Self::User { .. } => MentionSection::Members,
            Self::Everyone | Self::Here => MentionSection::Everyone,
            Self::Role { .. } => MentionSection::Roles,
        }
    }

    pub fn name(&self) -> &str {
        match self {
            Self::User { name, .. } | Self::Role { name, .. } => name,
            Self::Everyone => "everyone",
            Self::Here => "here",
        }
    }

    /// The text sent for this mention.
    pub fn wire(&self) -> String {
        match self {
            Self::User { id, .. } => user_wire(id),
            Self::Role { id, .. } => format!("<@&{id}>"),
            Self::Everyone => "@everyone".to_owned(),
            Self::Here => "@here".to_owned(),
        }
    }

    /// The pill the composer shows in place of the wire text. @everyone and
    /// @here already read as written, so they stay plain text.
    pub fn inline_token(&self) -> Option<InlineToken> {
        match self {
            Self::User { id, name, .. } => Some(user_token(id, name)),
            Self::Role { .. } => Some(mention_token(self.wire(), self.name())),
            Self::Everyone | Self::Here => None,
        }
    }
}

pub(super) fn user_token(id: &UserId, name: &str) -> InlineToken {
    mention_token(user_wire(id), name)
}

fn user_wire(id: &UserId) -> String {
    format!("<@{}>", id.as_str())
}

fn mention_token(wire: String, name: &str) -> InlineToken {
    InlineToken::new(wire.clone(), wire).with_label(format!("@{name}"))
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    fn member(nick: Option<&str>) -> GuildMember {
        serde_json::from_value(json!({
            "user": {"id": "7", "username": "ame", "global_name": "Ame Chan"}, "nick": nick,
        }))
        .expect("member")
    }

    #[test]
    fn users_and_roles_insert_as_pills_over_their_wire_text() {
        let media = Media::new("https://media.test/");
        let role: GuildRole =
            serde_json::from_value(json!({"id": "9", "name": "mods", "color": 0, "position": 1}))
                .expect("role");
        let tokens: Vec<_> = [
            MentionTarget::member(&member(Some("Ami")), &media),
            MentionTarget::member(&member(None), &media),
            MentionTarget::member(&member(Some("")), &media),
            MentionTarget::role(&role),
        ]
        .iter()
        .map(|target| {
            let token = target.inline_token().expect("token");
            (token.text().to_string(), token.label().to_string())
        })
        .collect();
        assert_eq!(
            tokens,
            [
                ("<@7>".to_owned(), "@Ami".to_owned()),
                ("<@7>".to_owned(), "@Ame Chan".to_owned()),
                ("<@7>".to_owned(), "@Ame Chan".to_owned()),
                ("<@&9>".to_owned(), "@mods".to_owned()),
            ]
        );
    }

    #[test]
    fn everyone_and_here_insert_as_text() {
        for (target, text) in [
            (MentionTarget::Everyone, "@everyone"),
            (MentionTarget::Here, "@here"),
        ] {
            assert!(target.inline_token().is_none());
            assert_eq!(target.wire(), text);
        }
    }
}
