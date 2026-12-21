//! Who is connected to which voice channel, and the screen shares there.

use serde::Deserialize;

use crate::{ChannelId, GuildId, GuildMember};

/// Names a screen share: the guild and channel it is in, and the voice
/// connection sharing it.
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

/// One voice connection. A `None` channel means it left.
#[derive(Debug, Deserialize)]
pub struct VoiceState {
    pub guild_id: Option<GuildId>,
    pub channel_id: Option<ChannelId>,
    pub connection_id: Option<String>,
    pub member: Option<GuildMember>,
    /// Set by a moderator.
    #[serde(default, rename = "mute")]
    pub guild_mute: bool,
    /// Set by a moderator.
    #[serde(default, rename = "deaf")]
    pub guild_deaf: bool,
    #[serde(default)]
    pub self_mute: bool,
    #[serde(default)]
    pub self_deaf: bool,
    #[serde(default)]
    pub self_stream: bool,
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    #[test]
    fn parses_a_voice_state_and_a_leave() {
        let joined: VoiceState = serde_json::from_value(json!({
            "guild_id": "1", "channel_id": "2", "user_id": "3", "connection_id": "c1",
            "session_id": "s", "mute": false, "self_mute": true, "version": 4,
            "member": {"user": {"id": "3", "username": "ame"}, "roles": []},
        }))
        .expect("voice state");
        assert_eq!(joined.channel_id, Some(ChannelId::new(2)));
        assert_eq!(joined.connection_id.as_deref(), Some("c1"));
        assert!(joined.self_mute && !joined.guild_mute && !joined.self_deaf);
        assert_eq!(joined.member.expect("member").user.username, "ame");

        let left: VoiceState = serde_json::from_value(json!({
            "guild_id": "1", "channel_id": null, "connection_id": "c1", "member": null,
        }))
        .expect("leave");
        assert!(left.channel_id.is_none() && left.member.is_none());
    }
}
