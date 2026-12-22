use base64::{Engine as _, engine::general_purpose::STANDARD};
use reqwest::Method;
use serde_json::json;

use fluxer_model::{ChannelTree, Guild, GuildEmoji, GuildId, GuildRole};

use super::Session;
use crate::Result;

const MOST_GUILDS: u32 = 200;

impl Session {
    pub async fn guilds(&self) -> Result<Vec<Guild>> {
        let request = self
            .request(Method::GET, path!["users", "@me", "guilds"])
            .query(&[("limit", MOST_GUILDS)]);
        self.send(request).await
    }

    pub async fn guild_emojis(&self, guild: &GuildId) -> Result<Vec<GuildEmoji>> {
        self.get(path!["guilds", guild, "emojis"]).await
    }

    pub async fn create_guild_emoji(
        &self,
        guild: &GuildId,
        name: &str,
        mime: &str,
        bytes: &[u8],
    ) -> Result<GuildEmoji> {
        let image = format!("data:{mime};base64,{}", STANDARD.encode(bytes));
        self.send(
            self.request(Method::POST, path!["guilds", guild, "emojis"])
                .json(&json!({ "name": name, "image": image })),
        )
        .await
    }

    pub async fn rename_guild_emoji(
        &self,
        guild: &GuildId,
        id: &str,
        name: &str,
    ) -> Result<GuildEmoji> {
        self.send(
            self.request(Method::PATCH, path!["guilds", guild, "emojis", id])
                .json(&json!({ "name": name })),
        )
        .await
    }

    pub async fn delete_guild_emoji(&self, guild: &GuildId, id: &str) -> Result<()> {
        let request = self.request(Method::DELETE, path!["guilds", guild, "emojis", id]);
        self.send_expecting_nothing(request).await
    }

    pub async fn channels(&self, guild: &GuildId) -> Result<ChannelTree> {
        let channels = self.get(path!["guilds", guild, "channels"]).await?;
        Ok(ChannelTree::new(channels))
    }

    pub async fn roles(&self, guild: &GuildId) -> Result<Vec<GuildRole>> {
        self.get(path!["guilds", guild, "roles"]).await
    }
}
