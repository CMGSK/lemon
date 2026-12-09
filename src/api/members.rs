use std::collections::HashMap;

use serde::Deserialize;

use super::{ChannelId, GuildId, User, UserId};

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
    #[serde(default)]
    pub roles: Vec<String>,
    pub presence: Option<MemberPresence>,
}

impl GuildMember {
    pub fn display_name(&self) -> &str {
        self.user.nick_or_display_name(self.nick.as_deref())
    }
}

#[derive(Debug, Deserialize)]
pub struct MemberPresence {
    pub status: Option<String>,
}

/// The answer to a member search, op 8.
#[derive(Debug, Deserialize)]
pub struct MembersChunk {
    members: Vec<GuildMember>,
    /// Only for the members who are online.
    #[serde(default)]
    presences: Vec<ChunkPresence>,
    #[serde(default)]
    pub nonce: Option<String>,
}

#[derive(Debug, Deserialize)]
struct ChunkPresence {
    user: PresenceUser,
    status: Option<String>,
}

#[derive(Debug, Deserialize)]
struct PresenceUser {
    id: UserId,
}

impl MembersChunk {
    /// The members found, each carrying its presence from the chunk.
    pub fn into_members(self) -> Vec<GuildMember> {
        let mut statuses: HashMap<_, _> = self
            .presences
            .into_iter()
            .map(|presence| (presence.user.id, presence.status))
            .collect();
        self.members
            .into_iter()
            .map(|mut member| {
                if let Some(status) = statuses.remove(&member.user.id) {
                    member.presence = Some(MemberPresence { status });
                }
                member
            })
            .collect()
    }
}

#[derive(Debug, Clone, Deserialize)]
pub struct GuildRole {
    pub id: String,
    pub name: String,
    pub color: u32,
    pub position: i32,
    #[serde(default)]
    pub mentionable: bool,
}
