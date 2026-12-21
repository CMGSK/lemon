use serde::Deserialize;

use crate::{GuildId, ReactionEmoji, User};

pub const CREATE_EXPRESSIONS: u64 = 1 << 43;
pub const MANAGE_EXPRESSIONS: u64 = 1 << 30;

#[derive(Clone, Debug, Deserialize)]
pub struct GuildEmoji {
    pub id: String,
    pub name: String,
    #[serde(default)]
    pub animated: bool,
    #[serde(default)]
    pub user: Option<User>,
}

impl GuildEmoji {
    pub fn reaction(&self) -> ReactionEmoji {
        ReactionEmoji {
            id: Some(self.id.clone()),
            name: self.name.clone(),
            animated: self.animated,
        }
    }

    pub fn tag(&self) -> String {
        let marker = if self.animated { "a" } else { "" };
        format!("<{marker}:{}:{}>", self.name, self.id)
    }
}

#[derive(Deserialize)]
pub struct GuildEmojisUpdate {
    pub guild_id: GuildId,
    pub emojis: Vec<GuildEmoji>,
}

pub fn valid_name(name: &str) -> bool {
    (2..=32).contains(&name.len())
        && name
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || byte == b'_')
}
