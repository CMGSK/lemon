use serde::Deserialize;

use crate::{ChannelId, GuildId, GuildMember};

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct StreamKey(String);

impl StreamKey {
    pub fn new(guild: &GuildId, channel: &ChannelId, connection_id: &str) -> Self {
        Self(format!("{guild}:{channel}:{connection_id}"))
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }
}

#[derive(Debug, Deserialize)]
pub struct VoiceState {
    pub guild_id: Option<GuildId>,
    pub channel_id: Option<ChannelId>,
    pub connection_id: Option<String>,
    pub member: Option<GuildMember>,
    #[serde(default, rename = "mute")]
    pub guild_mute: bool,
    #[serde(default, rename = "deaf")]
    pub guild_deaf: bool,
    #[serde(default)]
    pub self_mute: bool,
    #[serde(default)]
    pub self_deaf: bool,
    #[serde(default)]
    pub self_stream: bool,
}
