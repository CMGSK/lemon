//! Frames the server sends: the envelope, and the events lemon reads from it.

use serde::Deserialize;
use serde_json::value::RawValue;

use fluxer_model::{
    Channel, ChannelChange, ChannelId, ChunkPresence, GuildEmojisUpdate, GuildId, GuildMember,
    GuildRole, MemberListUpdate, MembersChunk, Message, MessageId, ReactionEvent, Relationship,
    RoleChange, RoleId, User, UserId, UserPresence, VoiceState,
};

pub enum GatewayEvent {
    /// A new session began. Whatever happened since the last one ended was
    /// never sent, unlike after a resume.
    SessionStarted,
    UserTraits(UserTraits),
    GuildFeatures(GuildFeatures),
    /// The account left a guild, or the guild was deleted.
    GuildRemoved(GuildId),
    GuildEmojis(GuildEmojisUpdate),
    Message(MessageEvent),
    SocialReady(SocialReady),
    PrivateChannelChanged(Channel),
    PrivateChannelRemoved(ChannelId),
    /// A guild's channels changed.
    GuildChannels(GuildId, ChannelChange),
    /// A guild's roles changed.
    GuildRoles(GuildId, RoleChange),
    /// A member got other roles, a new nickname or a new profile.
    GuildMember(GuildId, GuildMember),
    RelationshipChanged(Relationship),
    RelationshipRemoved(UserId),
    PresencesChanged(Vec<UserPresence>),
    MemberList(MemberListUpdate),
    /// Members found by a [`MemberSearch`].
    MembersChunk(MembersChunk),
    /// Everyone in a guild's voice channels, replacing what was known.
    GuildVoiceStates(GuildVoiceStates),
    /// A voice connection joined, changed, moved or left.
    VoiceState(VoiceState),
    /// A moderator moved our voice connection to this channel, or
    /// disconnected it when `None`. The server keeps us in the old room, so
    /// the call must leave it.
    VoiceMoved(Option<ChannelId>),
    VoiceServer(VoiceServer),
    /// The server turned down a voice join or update (op 12).
    VoiceRefused {
        code: String,
        message: String,
    },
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

/// The LiveKit room to join for the voice channel this session asked for.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct VoiceServer {
    pub token: String,
    pub endpoint: String,
    pub connection_id: String,
    #[serde(default)]
    pub channel_id: Option<ChannelId>,
    /// Present when everyone in the channel can do end-to-end encryption.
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

/// Single-pass `READY` payload: reads `user`, `session_id`, and `guilds` in one
/// streaming pass directly from the WebSocket text frame without allocating a
/// `serde_json::Value` DOM for the rest of the multi-megabyte `READY` object.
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

/// Several of a guild's channels changed at once, as in a reorder.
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

/// Several roles changed at once, as in a reorder.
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

/// A guild the session lost, for good or for the length of an outage.
#[derive(Deserialize)]
pub(super) struct LostGuild {
    pub(super) id: GuildId,
    pub(super) unavailable: Option<bool>,
}

/// A guild snapshot in READY or GUILD_CREATE.
#[derive(Deserialize)]
pub struct GuildVoiceStates {
    pub id: GuildId,
    // READY and GUILD_CREATE nest guild fields; GUILD_UPDATE sends them flat.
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

/// Deserializes a JSON array while skipping any malformed individual entries so
/// a partial/unexpected element in READY never drops the whole session snapshot.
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
    use fluxer_model::RelationshipKind;
    use serde_json::json;

    #[test]
    fn ready_carries_relationships_presence_and_private_channels() {
        let ready: SocialReady = serde_json::from_value(json!({
            "relationships": [
                {"id": "10", "type": 1, "user": {"id": "10", "username": "aria"}},
                {"id": "11", "type": 3},
                {"id": "12", "type": 4}
            ],
            "users": [{"id": "11", "username": "finn"}, {"id": "12", "username": "river"}],
            "presences": [{"user": {"id": "10"}, "status": "idle"}],
            "private_channels": [{
                "id": "100",
                "type": 1,
                "recipients": [{"id": "10", "username": "aria"}],
                "last_message_id": "101"
            }]
        }))
        .unwrap();
        let relationships = ready.relationships.unwrap();
        assert!(matches!(relationships[0].kind, RelationshipKind::Friend));
        assert!(matches!(relationships[1].kind, RelationshipKind::Incoming));
        assert!(matches!(relationships[2].kind, RelationshipKind::Outgoing));
        assert_eq!(relationships[1].id, ready.users[0].id);
        assert_eq!(ready.presences[0].user.id, relationships[0].id);
        assert_eq!(ready.presences[0].status.as_deref(), Some("idle"));
        let channels = ready.private_channels.unwrap();
        assert_eq!(channels[0].kind, fluxer_model::ChannelKind::DirectMessage);
        assert_eq!(channels[0].recipients[0].id, relationships[0].id);
        assert_eq!(channels[0].last_message_id, Some(MessageId::new(101)));
    }

    #[test]
    fn presence_batches_keep_guild_statuses_and_ignore_missing_status() {
        let batch: PresenceBatch = serde_json::from_value(json!({
            "guild_id": "1",
            "presences": [
                {"user": {"id": "10"}, "guild_id": "1", "status": "online"},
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
            [(UserId::new(10), "online"), (UserId::new(11), "offline")]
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
                "user": {"id": "7"}, "status": "idle", "mobile": false, "afk": false,
                "custom_status": null,
            }],
        }))
        .unwrap();
        let members: Vec<_> = chunk
            .into_members()
            .into_iter()
            .map(|member| {
                let status = member.presence.and_then(|presence| presence.status);
                (member.user.id, member.nick, status)
            })
            .collect();
        assert_eq!(
            members,
            [
                (
                    UserId::new(7),
                    Some("Ame".to_owned()),
                    Some("idle".to_owned())
                ),
                (UserId::new(8), None, None),
            ]
        );
    }

    #[test]
    fn voice_server_without_a_key_is_unencrypted() {
        let server: VoiceServer = serde_json::from_value(json!({
            "token": "jwt", "endpoint": "wss://voice.example", "guild_id": "1",
            "channel_id": "2", "connection_id": "abc",
        }))
        .unwrap();
        assert_eq!(server.token, "jwt");
        assert_eq!(server.endpoint, "wss://voice.example");
        assert_eq!(server.connection_id, "abc");
        assert_eq!(server.channel_id, Some(ChannelId::new(2)));
        assert_eq!(server.e2ee_key, None);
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

#[cfg(test)]
mod bench {
    use std::hint::black_box;
    use std::time::Instant;

    use super::{Message, Payload, ReadyPayload};
    use serde_json::{json, value::RawValue};

    /// A snowflake-shaped id unique per (kind, a, b), so every fixture id parses.
    fn id(kind: u64, a: usize, b: usize) -> String {
        (100_000_000_000_000_000 * kind + 1_000_000 * a as u64 + b as u64).to_string()
    }

    const READY_GUILDS: usize = 30;
    const READY_EMOJIS: usize = 40;
    const READY_VOICE_STATES: usize = 2;

    fn make_ready_json() -> String {
        let mut guilds = Vec::new();
        for g in 0..READY_GUILDS {
            let channels: Vec<_> = (0..50usize)
                .map(|c| {
                    json!({
                        "id": id(1, g, c),
                        "type": 0,
                        "name": format!("channel-{c}"),
                        "topic": "A realistic channel topic with metadata that READY always includes",
                        "position": c,
                        "permission_overwrites": [
                            {"id": "100", "type": 0, "allow": "1024", "deny": "0"},
                            {"id": "101", "type": 0, "allow": "2048", "deny": "0"}
                        ]
                    })
                })
                .collect();
            let emojis: Vec<_> = (0..READY_EMOJIS)
                .map(|e| {
                    json!({
                        "id": id(2, g, e),
                        "name": format!("custom_emoji_{e}"),
                        "animated": e.is_multiple_of(5),
                        "available": true
                    })
                })
                .collect();
            let voice_states: Vec<_> = (0..READY_VOICE_STATES)
                .map(|v| {
                    json!({
                        "guild_id": id(3, g, 0),
                        "channel_id": id(4, g, v),
                        "connection_id": format!("conn_{g}_{v}"),
                        "self_mute": false,
                        "self_deaf": false,
                        "mute": false,
                        "deaf": false,
                        "member": { "user": { "id": id(5, g, v), "username": format!("user_{v}") } }
                    })
                })
                .collect();
            guilds.push(json!({
                "id": id(3, g, 0),
                "properties": { "name": format!("Guild {g}"), "features": ["ANIMATED_ICON"] },
                "channels": channels,
                "emojis": emojis,
                "voice_states": voice_states,
            }));
        }
        let presences: Vec<_> = (0..200usize)
            .map(|p| {
                json!({
                    "user": { "id": id(6, p, 0) },
                    "status": "online",
                    "activities": [{ "name": "Playing Game", "type": 0, "state": "In match" }]
                })
            })
            .collect();
        json!({
            "op": 0,
            "s": 1,
            "t": "READY",
            "d": {
                "session_id": "sess_bench_1234567890",
                "user": { "id": id(7, 0, 0), "username": "bench", "traits": ["nitro"] },
                "guilds": guilds,
                "presences": presences,
            }
        })
        .to_string()
    }

    fn make_presence_json() -> String {
        json!({
            "op": 0,
            "s": 42,
            "t": "PRESENCE_UPDATE",
            "d": {
                "user": { "id": "123456789012345678", "username": "someone" },
                "guild_id": "987654321098765432",
                "status": "idle",
                "client_status": { "desktop": "idle" },
                "activities": [{
                    "name": "Visual Studio Code",
                    "type": 0,
                    "details": "Editing gateway.rs",
                    "state": "Workspace: lemon",
                    "timestamps": { "start": 1700000000000i64 },
                    "assets": { "large_image": "rust", "large_text": "Rust" }
                }]
            }
        })
        .to_string()
    }

    fn make_message_json() -> String {
        json!({
            "op": 0,
            "s": 99,
            "t": "MESSAGE_CREATE",
            "d": {
                "id": "555555555555555555",
                "channel_id": "444444444444444444",
                "type": 0,
                "content": "Hey <@123456789>, check out https://example.com/perf!",
                "timestamp": "2026-01-01T12:00:00.000Z",
                "author": { "id": "111111111111111111", "username": "alice", "global_name": "Alice" },
                "mentions": [{ "id": "123456789", "username": "bob" }],
                "attachments": [],
                "embeds": []
            }
        })
        .to_string()
    }

    fn parse_ready(text: &str) -> ReadyPayload {
        let payload: Payload<'_> = serde_json::from_str(text).unwrap();
        serde_json::from_str(payload.d.map(RawValue::get).unwrap_or("null")).unwrap()
    }

    fn parse_message(text: &str) -> Message {
        let payload: Payload<'_> = serde_json::from_str(text).unwrap();
        serde_json::from_str(payload.d.map(RawValue::get).unwrap_or("null")).unwrap()
    }

    /// Runs in the normal suite so a model change cannot silently turn the
    /// benchmark into a measurement of a parse error.
    #[test]
    fn benchmark_fixtures_parse_completely() {
        let ready = parse_ready(&make_ready_json());
        assert_eq!(ready.guilds.len(), READY_GUILDS);
        for guild in &ready.guilds {
            assert_eq!(guild.emojis.as_ref().map_or(0, Vec::len), READY_EMOJIS);
            assert_eq!(guild.voice_states.len(), READY_VOICE_STATES);
        }
        assert!(ready.user.is_some());
        assert_eq!(parse_message(&make_message_json()).mentions.len(), 1);
        let presence_text = make_presence_json();
        let presence: Payload<'_> = serde_json::from_str(&presence_text).unwrap();
        assert_eq!(presence.t, Some("PRESENCE_UPDATE"));
    }

    #[test]
    #[ignore]
    fn gateway_benchmark() {
        let ready_text = make_ready_json();
        let presence_text = make_presence_json();
        let message_text = make_message_json();

        // 1. READY parse (10 iterations of ~2 MB READY payload)
        let t_ready = Instant::now();
        for _ in 0..10 {
            let payload: Payload<'_> = serde_json::from_str(&ready_text).unwrap();
            let raw_d = payload.d.map(RawValue::get).unwrap_or("null");
            let ready: ReadyPayload = serde_json::from_str(raw_d).unwrap();
            black_box(ready.guilds.len());
        }
        let ready_10_ms = t_ready.elapsed().as_secs_f64() * 1e3;

        // 2. Ignored PRESENCE_UPDATE parse (10,000 events)
        let t_ign = Instant::now();
        for _ in 0..10_000 {
            let payload: Payload<'_> = serde_json::from_str(&presence_text).unwrap();
            black_box((payload.op, payload.t, payload.s));
        }
        let ignored_10k_ms = t_ign.elapsed().as_secs_f64() * 1e3;

        // 3. MESSAGE_CREATE parse (5,000 events)
        let t_msg = Instant::now();
        for _ in 0..5_000 {
            let payload: Payload<'_> = serde_json::from_str(&message_text).unwrap();
            let raw_d = payload.d.map(RawValue::get).unwrap_or("null");
            let msg: Message = serde_json::from_str(raw_d).unwrap();
            black_box(msg.id);
        }
        let messages_5k_ms = t_msg.elapsed().as_secs_f64() * 1e3;

        println!(
            "BENCH {{\"ready_10_ms\":{ready_10_ms:.3},\"ignored_10k_ms\":{ignored_10k_ms:.3},\"messages_5k_ms\":{messages_5k_ms:.3}}}"
        );
    }
}
