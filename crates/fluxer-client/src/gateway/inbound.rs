use serde::Deserialize;
use serde_json::value::RawValue;

use fluxer_model::{
    Channel, ChannelChange, ChannelId, ChunkPresence, GuildEmojisUpdate, GuildId, GuildMember,
    GuildRole, MemberListUpdate, MembersChunk, Message, MessageId, ReactionEvent, Relationship,
    RoleChange, RoleId, User, UserId, UserPresence, VoiceState,
};

pub enum GatewayEvent {
    SessionStarted,
    UserTraits(UserTraits),
    GuildFeatures(GuildFeatures),
    GuildRemoved(GuildId),
    GuildEmojis(GuildEmojisUpdate),
    Message(MessageEvent),
    SocialReady(SocialReady),
    PrivateChannelChanged(Channel),
    PrivateChannelRemoved(ChannelId),
    GuildChannels(GuildId, ChannelChange),
    GuildRoles(GuildId, RoleChange),
    GuildMember(GuildId, GuildMember),
    RelationshipChanged(Relationship),
    RelationshipRemoved(UserId),
    PresencesChanged(Vec<UserPresence>),
    MemberList(MemberListUpdate),
    MembersChunk(MembersChunk),
    GuildVoiceStates(GuildVoiceStates),
    VoiceState(VoiceState),
    VoiceMoved(Option<ChannelId>),
    VoiceServer(VoiceServer),
    VoiceRefused { code: String, message: String },
}

pub enum MessageEvent {
    Created(Message),
    Edited(Message),
    Deleted {
        id: MessageId,
        channel_id: ChannelId,
    },
    Reacted(ReactionEvent),
}

pub(super) fn reacted(event: ReactionEvent) -> GatewayEvent {
    GatewayEvent::Message(MessageEvent::Reacted(event))
}

impl MessageEvent {
    pub fn channel_id(&self) -> &ChannelId {
        match self {
            Self::Created(message) | Self::Edited(message) => &message.channel_id,
            Self::Deleted { channel_id, .. } => channel_id,
            Self::Reacted(event) => &event.channel_id,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct VoiceServer {
    pub token: String,
    pub endpoint: String,
    pub connection_id: String,
    #[serde(default)]
    pub channel_id: Option<ChannelId>,
    #[serde(default)]
    pub e2ee_key: Option<String>,
}

#[derive(Deserialize)]
pub(super) struct Payload<'a> {
    pub(super) op: u8,
    #[serde(borrow, default)]
    pub(super) d: Option<&'a RawValue>,
    pub(super) s: Option<u64>,
    #[serde(borrow)]
    pub(super) t: Option<&'a str>,
}

#[derive(Deserialize)]
pub(super) struct Refusal {
    pub(super) code: String,
    pub(super) message: String,
}

#[derive(Deserialize)]
pub(super) struct Hello {
    pub(super) heartbeat_interval: u64,
}

#[derive(Deserialize)]
pub(super) struct ReadyPayload {
    #[serde(default)]
    pub(super) user: Option<UserTraits>,
    #[serde(default)]
    pub(super) session_id: Option<String>,
    #[serde(default)]
    pub(super) guilds: Vec<GuildVoiceStates>,
}

#[derive(Deserialize)]
pub struct SocialReady {
    pub relationships: Option<Vec<Relationship>>,
    pub private_channels: Option<Vec<Channel>>,
    #[serde(default)]
    pub presences: Vec<UserPresence>,
    #[serde(default)]
    pub users: Vec<User>,
}

#[derive(Deserialize)]
pub(super) struct PresenceBatch {
    pub(super) presences: Vec<UserPresence>,
}

pub(super) fn channel_changed(channel: Channel) -> GatewayEvent {
    match channel.guild_id {
        Some(guild) => GatewayEvent::GuildChannels(guild, ChannelChange::Upserted(vec![channel])),
        None => GatewayEvent::PrivateChannelChanged(channel),
    }
}

#[derive(Deserialize)]
pub(super) struct RemovedChannel {
    id: ChannelId,
    #[serde(default)]
    guild_id: Option<GuildId>,
}

impl From<RemovedChannel> for GatewayEvent {
    fn from(channel: RemovedChannel) -> Self {
        match channel.guild_id {
            Some(guild) => Self::GuildChannels(guild, ChannelChange::Removed(channel.id)),
            None => Self::PrivateChannelRemoved(channel.id),
        }
    }
}

#[derive(Deserialize)]
pub(super) struct ChannelBatch {
    guild_id: GuildId,
    #[serde(deserialize_with = "lenient_vec")]
    channels: Vec<Channel>,
}

impl From<ChannelBatch> for GatewayEvent {
    fn from(batch: ChannelBatch) -> Self {
        Self::GuildChannels(batch.guild_id, ChannelChange::Upserted(batch.channels))
    }
}

#[derive(Deserialize)]
pub(super) struct ChangedRole {
    guild_id: GuildId,
    role: GuildRole,
}

impl From<ChangedRole> for GatewayEvent {
    fn from(changed: ChangedRole) -> Self {
        Self::GuildRoles(changed.guild_id, RoleChange::Upserted(vec![changed.role]))
    }
}

#[derive(Deserialize)]
pub(super) struct RoleBatch {
    guild_id: GuildId,
    #[serde(deserialize_with = "lenient_vec")]
    roles: Vec<GuildRole>,
}

impl From<RoleBatch> for GatewayEvent {
    fn from(batch: RoleBatch) -> Self {
        Self::GuildRoles(batch.guild_id, RoleChange::Upserted(batch.roles))
    }
}

#[derive(Deserialize)]
pub(super) struct RemovedRole {
    guild_id: GuildId,
    role_id: RoleId,
}

impl From<RemovedRole> for GatewayEvent {
    fn from(removed: RemovedRole) -> Self {
        Self::GuildRoles(removed.guild_id, RoleChange::Removed(removed.role_id))
    }
}

#[derive(Deserialize)]
pub(super) struct ChangedMember {
    guild_id: GuildId,
    #[serde(flatten)]
    member: GuildMember,
}

impl From<ChangedMember> for GatewayEvent {
    fn from(changed: ChangedMember) -> Self {
        Self::GuildMember(changed.guild_id, changed.member)
    }
}

#[derive(Deserialize)]
pub(super) struct Removed<Id> {
    pub(super) id: Id,
}

#[derive(Deserialize)]
pub struct UserTraits {
    pub id: UserId,
    pub traits: Option<Vec<String>>,
}

#[derive(Deserialize)]
pub struct GuildFeatures {
    pub id: GuildId,
    pub features: Option<Vec<String>>,
}

#[derive(Deserialize)]
pub(super) struct LostGuild {
    pub(super) id: GuildId,
    pub(super) unavailable: Option<bool>,
}

#[derive(Deserialize)]
pub struct GuildVoiceStates {
    pub id: GuildId,
    // Nested in READY and GUILD_CREATE, flat in GUILD_UPDATE.
    pub properties: Option<GuildProperties>,
    #[serde(default)]
    pub voice_states: Vec<VoiceState>,
    #[serde(default, deserialize_with = "lenient_vec")]
    pub members: Vec<GuildMember>,
    #[serde(default, deserialize_with = "lenient_vec")]
    pub presences: Vec<ChunkPresence>,
    #[serde(default, deserialize_with = "lenient_vec")]
    pub roles: Vec<GuildRole>,
    #[serde(default)]
    pub emojis: Option<Vec<fluxer_model::GuildEmoji>>,
}

#[derive(Deserialize)]
pub struct GuildProperties {
    pub features: Option<Vec<String>>,
    #[serde(default)]
    pub owner_id: Option<UserId>,
}

fn lenient_vec<'de, D, T>(deserializer: D) -> Result<Vec<T>, D::Error>
where
    D: serde::Deserializer<'de>,
    T: serde::de::DeserializeOwned,
{
    let items: Option<Vec<Box<RawValue>>> = Option::deserialize(deserializer)?;
    Ok(items
        .unwrap_or_default()
        .into_iter()
        .filter_map(|raw| serde_json::from_str::<T>(raw.get()).ok())
        .collect())
}

#[derive(Deserialize)]
pub(super) struct Deleted {
    pub(super) id: MessageId,
    pub(super) channel_id: ChannelId,
}

#[derive(Deserialize)]
pub(super) struct DeletedBatch {
    pub(super) ids: Vec<MessageId>,
    pub(super) channel_id: ChannelId,
}

#[cfg(test)]
mod tests {
    use super::*;

    use serde_json::json;

    #[test]
    fn presence_batches_keep_guild_statuses_and_ignore_missing_status() {
        let batch: PresenceBatch = serde_json::from_value(json!({
            "guild_id": "1",
            "presences": [
                {"user": {"id": "10"}, "guild_id": "1", "status": "online", "mobile": true},
                {"user": {"id": "11"}, "status": "offline"},
                {"user": {"id": "12"}, "custom_status": null}
            ]
        }))
        .unwrap();
        let statuses: Vec<_> = batch
            .presences
            .iter()
            .filter_map(UserPresence::reported_status)
            .collect();
        assert_eq!(
            statuses,
            [
                (UserId::new(10), "online", true),
                (UserId::new(11), "offline", false)
            ]
        );
    }

    #[test]
    fn members_chunk_carries_members_presences_and_nonce() {
        let chunk: MembersChunk = serde_json::from_value(json!({
            "guild_id": "1", "chunk_index": 0, "chunk_count": 1, "nonce": "m3",
            "members": [
                {"user": {"id": "7", "username": "ame"}, "nick": "Ame", "roles": ["9"]},
                {"user": {"id": "8", "username": "kit"}},
            ],
            "presences": [{
                "user": {"id": "7"}, "status": "online", "mobile": true, "afk": false,
                "custom_status": null,
            }],
        }))
        .unwrap();
        let members: Vec<_> = chunk
            .into_members()
            .into_iter()
            .map(|member| {
                let presence = member
                    .presence
                    .map(|presence| (presence.status, presence.mobile));
                (member.user.id, member.nick, presence)
            })
            .collect();
        assert_eq!(
            members,
            [
                (
                    UserId::new(7),
                    Some("Ame".to_owned()),
                    Some((Some("online".to_owned()), true))
                ),
                (UserId::new(8), None, None),
            ]
        );
    }

    #[test]
    fn voice_server_carries_the_e2ee_key() {
        let server: VoiceServer = serde_json::from_value(json!({
            "token": "jwt", "endpoint": "wss://voice.example",
            "connection_id": "abc", "e2ee_key": "secret",
        }))
        .unwrap();
        assert_eq!(server.channel_id, None);
        assert_eq!(server.e2ee_key.as_deref(), Some("secret"));
    }
}
