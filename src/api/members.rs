use serde::Deserialize;

use super::{ChannelId, GuildId, User};

/// Inclusive row indices, including group headers.
pub type MemberRange = [usize; 2];

#[derive(Debug, Deserialize)]
pub struct MemberListUpdate {
    pub guild_id: GuildId,
    #[serde(rename = "id")] // Jesus fuck Fluxer why
    pub list_id: String,
    pub channel_id: Option<ChannelId>,
    pub member_count: usize,
    pub groups: Vec<MemberGroup>,
    pub ops: Vec<MemberListOp>,
}

impl MemberListUpdate {
    pub fn is_member_list_update(&self, guild: &GuildId, channel: &ChannelId) -> bool {
        &self.guild_id == guild
            && self
                .channel_id
                .as_ref()
                .map_or_else(|| self.list_id == channel.as_str(), |id| id == channel)
    }
}

#[derive(Debug, Deserialize)]
#[serde(tag = "op", rename_all = "UPPERCASE")]
pub enum MemberListOp {
    Sync {
        range: MemberRange,
        items: Vec<MemberListItem>,
    },
    #[serde(other)]
    Other,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum MemberListItem {
    Group(MemberGroup),
    Member(GuildMember),
}

#[derive(Debug, Deserialize)]
pub struct MemberGroup {
    pub id: String,
    pub count: usize,
}

#[derive(Debug, Deserialize)]
pub struct GuildMember {
    pub user: User,
    pub nick: Option<String>,
    pub avatar: Option<String>,
    #[serde(default)]
    pub profile_flags: u32,
    #[serde(default)]
    pub roles: Vec<String>,
    pub presence: Option<MemberPresence>,
}

#[derive(Debug, Deserialize)]
pub struct MemberPresence {
    pub status: Option<String>,
}

#[derive(Debug, Deserialize)]
pub struct GuildRole {
    pub id: String,
    pub name: String,
    pub color: u32,
    pub position: i32,
}
