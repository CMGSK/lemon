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
    pub fn members(&self) -> impl Iterator<Item = &GuildMember> {
        self.ops
            .iter()
            .filter_map(|op| match op {
                MemberListOp::Sync { items, .. } => Some(items),
                MemberListOp::Other => None,
            })
            .flatten()
            .filter_map(|item| match item {
                MemberListItem::Member(member) => Some(member),
                MemberListItem::Group(_) => None,
            })
    }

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
    #[serde(default)]
    pub mobile: bool,
}

/// The answer to a member search, op 8.
#[derive(Debug, Deserialize)]
pub struct MembersChunk {
    #[serde(default)]
    pub guild_id: Option<GuildId>,
    members: Vec<GuildMember>,
    /// Only for the members who are online.
    #[serde(default)]
    presences: Vec<ChunkPresence>,
    #[cfg(test)]
    #[serde(default)]
    pub nonce: Option<String>,
}

#[derive(Debug, Deserialize)]
pub struct ChunkPresence {
    pub user: PresenceUser,
    pub status: Option<String>,
    #[serde(default)]
    pub mobile: bool,
}

#[derive(Debug, Deserialize)]
pub struct PresenceUser {
    pub id: UserId,
}

/// Attaches gateway presence statuses to matching members in place.
pub fn attach_presences(members: &mut [GuildMember], presences: Vec<ChunkPresence>) {
    if presences.is_empty() || members.is_empty() {
        return;
    }
    let mut statuses: HashMap<_, _> = presences
        .into_iter()
        .map(|presence| {
            (
                presence.user.id,
                MemberPresence {
                    status: presence.status,
                    mobile: presence.mobile,
                },
            )
        })
        .collect();
    for member in members {
        if let Some(presence) = statuses.remove(&member.user.id) {
            member.presence = Some(presence);
        }
    }
}

impl MembersChunk {
    /// The members found, each carrying its presence from the chunk.
    pub fn into_members(mut self) -> Vec<GuildMember> {
        attach_presences(&mut self.members, self.presences);
        self.members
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
    #[serde(default)]
    pub permissions: String,
}

impl GuildRole {
    pub fn permission_bits(&self) -> u64 {
        self.permissions.parse().unwrap_or(0)
    }
}
