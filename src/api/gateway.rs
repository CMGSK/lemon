use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;

use futures::channel::mpsc::{self, UnboundedReceiver, UnboundedSender};
use futures::{SinkExt as _, StreamExt as _};
use serde::Deserialize;
use serde_json::{Value, json, value::RawValue};
use tokio::net::TcpStream;
use tokio::task::JoinHandle;
use tokio::time::{Instant, interval_at};
use tokio_tungstenite::tungstenite::Message as Frame;
use tokio_tungstenite::{MaybeTlsStream, WebSocketStream, connect_async};

use fluxer_model::{
    Channel, ChannelId, ChunkPresence, ClearedReactions, GuildEmojisUpdate, GuildId, GuildMember,
    GuildRole, ManyReactions, MemberListUpdate, MemberRange, MembersChunk, Message, MessageId,
    OneReaction, ReactionEvent, Relationship, StreamKey, User, UserId, UserPresence, VoiceState,
};

use super::Session;

const MIN_BACKOFF: Duration = Duration::from_secs(1);
const MAX_BACKOFF: Duration = Duration::from_secs(30);
/// Close codes after which reconnecting would fail the same way: bad token,
/// bad shard, sharding required, unsupported API version.
const FATAL_CLOSES: [u16; 4] = [4004, 4010, 4011, 4012];
/// Close codes that end the session, so the next connection identifies anew.
const SESSION_CLOSES: [u16; 2] = [4007, 4009];
const MEMBER_SEARCH_LIMIT: usize = 25;

pub enum GatewayEvent {
    UserTraits(UserTraits),
    GuildFeatures(GuildFeatures),
    GuildEmojis(GuildEmojisUpdate),
    Message(MessageEvent),
    SocialReady(SocialReady),
    PrivateChannelChanged(Channel),
    ChannelRemoved(ChannelId),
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

fn reacted(event: ReactionEvent) -> GatewayEvent {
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

pub struct Gateway {
    commands: UnboundedSender<Command>,
    joins: AtomicU64,
    task: JoinHandle<()>,
}

enum Command {
    Focus(GuildId),
    Join(VoiceJoin),
    /// Applies only while the join it names is the current one.
    Update(JoinId, VoiceFlags),
    Leave(JoinId),
    SubscribeMembers(Option<(ChannelId, Vec<MemberRange>)>),
    RequestMembers {
        guild: GuildId,
        query: String,
        nonce: String,
    },
}

/// Tells one [`VoiceSession`] apart from the next. A moderator can move a
/// join to another channel, so the channel cannot.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct JoinId(u64);

struct VoiceJoin {
    id: JoinId,
    guild: GuildId,
    channel: ChannelId,
    flags: VoiceFlags,
}

#[derive(Clone, Default, PartialEq, Eq)]
struct VoiceFlags {
    /// The streamer's connection id.
    watching: Option<String>,
    self_mute: bool,
    self_deaf: bool,
    streaming: bool,
}

impl Gateway {
    /// Runs the connection on `runtime` until the returned gateway is dropped.
    pub fn connect(
        session: &Session,
        runtime: &tokio::runtime::Handle,
    ) -> (Self, UnboundedReceiver<GatewayEvent>) {
        let (events, received) = mpsc::unbounded();
        let (commands, command_requests) = mpsc::unbounded();
        let connection = Connection {
            url: format!("{}?v=1&encoding=json", session.gateway_url()),
            token: session.token().to_owned(),
            events,
            resume: None,
            seq: None,
            ready: false,
            focused: None,
            members: None,
            sent_members: None,
            voice: None,
        };
        let task = runtime.spawn(connection.run(command_requests));
        let joins = AtomicU64::new(0);
        (
            Self {
                commands,
                joins,
                task,
            },
            received,
        )
    }

    /// Large guilds only send events to sessions that say they are looking
    /// at them.
    pub fn focus_guild(&self, guild: GuildId) {
        self.commands.unbounded_send(Command::Focus(guild)).ok();
    }

    pub fn subscribe_members(&self, members: Option<(ChannelId, Vec<MemberRange>)>) {
        self.commands
            .unbounded_send(Command::SubscribeMembers(members))
            .ok();
    }

    pub fn member_search(&self, guild: GuildId) -> MemberSearch {
        MemberSearch {
            commands: self.commands.clone(),
            guild,
        }
    }

    /// Joins unmuted with the mic and no camera or stream. The server answers with
    /// [`GatewayEvent::VoiceServer`]; dropping the session leaves.
    pub fn join_voice(&self, guild: GuildId, channel: ChannelId) -> VoiceSession {
        let id = JoinId(self.joins.fetch_add(1, Ordering::Relaxed));
        let join = VoiceJoin {
            id,
            guild,
            channel,
            flags: VoiceFlags::default(),
        };
        self.commands.unbounded_send(Command::Join(join)).ok();
        VoiceSession {
            commands: self.commands.clone(),
            id,
            flags: VoiceFlags::default(),
        }
    }
}

impl Drop for Gateway {
    fn drop(&mut self) {
        self.task.abort();
    }
}

/// Finds a guild's members by name without the moderator rights the REST
/// member search needs.
#[derive(Clone)]
pub struct MemberSearch {
    commands: UnboundedSender<Command>,
    guild: GuildId,
}

impl MemberSearch {
    /// Members whose nick, username or global name starts with `query`. The
    /// answer is a [`GatewayEvent::MembersChunk`] carrying the returned nonce.
    pub fn request(&self, query: &str) -> String {
        static COUNTER: AtomicU64 = AtomicU64::new(0);
        let nonce = format!("m{}", COUNTER.fetch_add(1, Ordering::Relaxed));
        self.commands
            .unbounded_send(Command::RequestMembers {
                guild: self.guild,
                query: query.to_owned(),
                nonce: nonce.clone(),
            })
            .ok();
        nonce
    }
}

pub struct VoiceSession {
    commands: UnboundedSender<Command>,
    id: JoinId,
    flags: VoiceFlags,
}

impl VoiceSession {
    /// Tells the server whose stream this client watches, so the streamer
    /// sees it among the viewers. `connection_id` is the streamer's.
    pub fn watch(&mut self, connection_id: Option<&str>) {
        self.flags.watching = connection_id.map(str::to_owned);
        self.update();
    }

    /// Shows everyone in the channel that this user muted or deafened itself.
    pub fn mute(&mut self, muted: bool, deafened: bool) {
        (self.flags.self_mute, self.flags.self_deaf) = (muted, deafened);
        self.update();
    }

    /// Lists our screen share for everyone in the channel, or stops listing it.
    pub fn stream(&mut self, streaming: bool) {
        self.flags.streaming = streaming;
        self.update();
    }

    fn update(&self) {
        self.commands
            .unbounded_send(Command::Update(self.id, self.flags.clone()))
            .ok();
    }
}

impl Drop for VoiceSession {
    fn drop(&mut self) {
        self.commands.unbounded_send(Command::Leave(self.id)).ok();
    }
}

type Socket = WebSocketStream<MaybeTlsStream<TcpStream>>;

struct Connection {
    url: String,
    token: String,
    events: UnboundedSender<GatewayEvent>,
    resume: Option<String>,
    seq: Option<u64>,
    /// Commands wait until the server has answered IDENTIFY or RESUME.
    ready: bool,
    focused: Option<GuildId>,
    members: Option<(ChannelId, Vec<MemberRange>)>,
    sent_members: Option<(GuildId, ChannelId)>,
    voice: Option<Voice>,
}

struct Voice {
    join: VoiceJoin,
    /// Known once the server answers the join with a voice server.
    connection_id: Option<String>,
}

enum Disconnect {
    Retry(String),
    Expired(String),
    Fatal(String),
    Stop,
}

#[derive(Deserialize)]
struct Payload<'a> {
    op: u8,
    #[serde(borrow, default)]
    d: Option<&'a RawValue>,
    s: Option<u64>,
    #[serde(borrow)]
    t: Option<&'a str>,
}

#[derive(Deserialize)]
struct Refusal {
    code: String,
    message: String,
}

#[derive(Deserialize)]
struct Hello {
    heartbeat_interval: u64,
}

/// Single-pass `READY` payload: reads `user`, `session_id`, and `guilds` in one
/// streaming pass directly from the WebSocket text frame without allocating a
/// `serde_json::Value` DOM for the rest of the multi-megabyte `READY` object.
#[derive(Deserialize)]
struct ReadyPayload {
    #[serde(default)]
    user: Option<UserTraits>,
    #[serde(default)]
    session_id: Option<String>,
    #[serde(default)]
    guilds: Vec<GuildVoiceStates>,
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
struct PresenceBatch {
    presences: Vec<UserPresence>,
}

#[derive(Deserialize)]
struct Removed<Id> {
    id: Id,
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
    pub emojis: Option<Vec<super::GuildEmoji>>,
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
struct Deleted {
    id: MessageId,
    channel_id: ChannelId,
}

impl Connection {
    async fn run(mut self, mut commands: UnboundedReceiver<Command>) {
        let mut backoff = MIN_BACKOFF;
        loop {
            match self.connect_once(&mut commands, &mut backoff).await {
                Disconnect::Retry(reason) => eprintln!("gateway: {reason}, reconnecting"),
                Disconnect::Expired(reason) => {
                    eprintln!("gateway: {reason}, starting a new session");
                    self.resume = None;
                }
                Disconnect::Fatal(reason) => {
                    eprintln!("gateway: {reason}, giving up");
                    return;
                }
                Disconnect::Stop => return,
            }
            tokio::time::sleep(backoff).await;
            backoff = (backoff * 2).min(MAX_BACKOFF);
        }
    }

    async fn connect_once(
        &mut self,
        commands: &mut UnboundedReceiver<Command>,
        backoff: &mut Duration,
    ) -> Disconnect {
        self.ready = false;
        let mut socket = match connect_async(&self.url).await {
            Ok((socket, _)) => socket,
            Err(error) => return Disconnect::Retry(error.to_string()),
        };
        let hello_text = match next_text(&mut socket).await {
            Ok(text) => text,
            Err(disconnect) => return disconnect,
        };
        let hello = match serde_json::from_str::<Payload<'_>>(&hello_text) {
            Ok(payload) if payload.op == 10 => payload,
            Ok(payload) => {
                return Disconnect::Retry(format!("expected hello, got op {}", payload.op));
            }
            Err(error) => return Disconnect::Retry(format!("malformed payload: {error}")),
        };
        let Some(hello_d) = hello.d else {
            return Disconnect::Retry("malformed hello".into());
        };
        let Ok(Hello { heartbeat_interval }) = serde_json::from_str(hello_d.get()) else {
            return Disconnect::Retry("malformed hello".into());
        };
        let period = Duration::from_millis(heartbeat_interval);
        let mut heartbeat = interval_at(Instant::now() + period, period);
        let mut acked = true;

        if let Err(disconnect) = self.handshake(&mut socket).await {
            return disconnect;
        }
        loop {
            tokio::select! {
                _ = heartbeat.tick() => {
                    if !acked {
                        return Disconnect::Retry("heartbeat went unanswered".into());
                    }
                    acked = false;
                    if let Err(disconnect) = self.heartbeat(&mut socket).await {
                        return disconnect;
                    }
                }
                command = commands.next(), if self.ready => {
                    let Some(command) = command else { return Disconnect::Stop };
                    if let Err(disconnect) = self.apply(command, &mut socket).await {
                        return disconnect;
                    }
                }
                text = next_text(&mut socket) => {
                    let text = match text {
                        Ok(text) => text,
                        Err(disconnect) => return disconnect,
                    };
                    let payload: Payload<'_> = match serde_json::from_str(&text) {
                        Ok(payload) => payload,
                        Err(error) => {
                            return Disconnect::Retry(format!("malformed payload: {error}"));
                        }
                    };
                    let result = match payload.op {
                        0 => self.dispatch(payload, &mut socket, backoff).await,
                        1 => self.heartbeat(&mut socket).await,
                        7 => Err(Disconnect::Retry("server asked to reconnect".into())),
                        9 => {
                            self.resume = None;
                            self.handshake(&mut socket).await
                        }
                        11 => {
                            acked = true;
                            Ok(())
                        }
                        12 => self.refused(payload.d),
                        _ => Ok(()),
                    };
                    if let Err(disconnect) = result {
                        return disconnect;
                    }
                }
            }
        }
    }

    async fn apply(&mut self, command: Command, socket: &mut Socket) -> Result<(), Disconnect> {
        match command {
            Command::Focus(guild) => {
                let request = focus(&guild);
                self.focused = Some(guild);
                self.members = None;
                send(socket, request).await?;
                self.send_members(socket).await
            }
            Command::SubscribeMembers(members) => {
                self.members = members;
                self.send_members(socket).await
            }
            Command::RequestMembers {
                guild,
                query,
                nonce,
            } => send(socket, request_members(&guild, &query, &nonce)).await,
            Command::Update(id, flags) => {
                let Some(voice) = self.voice.as_mut().filter(|voice| voice.join.id == id) else {
                    return Ok(());
                };
                voice.join.flags = flags;
                // A join without a connection id would open a second
                // connection. The voice server answer sends this update.
                match &voice.connection_id {
                    Some(_) => send(socket, voice_state(voice)).await,
                    None => Ok(()),
                }
            }
            Command::Join(join) => {
                if let Some(previous) = self.voice.take() {
                    send(socket, leave(&previous)).await?;
                }
                let voice = Voice {
                    join,
                    connection_id: None,
                };
                let request = voice_state(&voice);
                self.voice = Some(voice);
                send(socket, request).await
            }
            Command::Leave(id) => match self.voice.take() {
                Some(voice) if voice.join.id == id => send(socket, leave(&voice)).await,
                other => {
                    self.voice = other;
                    Ok(())
                }
            },
        }
    }

    async fn handshake(&self, socket: &mut Socket) -> Result<(), Disconnect> {
        let payload = match &self.resume {
            Some(session_id) => json!({"op": 6, "d": {
                "token": self.token, "session_id": session_id, "seq": self.seq,
            }}),
            None => json!({"op": 2, "d": {
                "token": self.token,
                // A voice channel is end-to-end encrypted only while every
                // client in it says it can be.
                "properties": {
                    "os": std::env::consts::OS, "browser": "lemon", "device": "desktop",
                    "e2ee_capable": true,
                },
            }}),
        };
        send(socket, payload).await
    }

    async fn heartbeat(&self, socket: &mut Socket) -> Result<(), Disconnect> {
        send(socket, json!({"op": 1, "d": self.seq})).await
    }

    async fn dispatch(
        &mut self,
        payload: Payload<'_>,
        socket: &mut Socket,
        backoff: &mut Duration,
    ) -> Result<(), Disconnect> {
        if payload.s.is_some() {
            self.seq = payload.s;
        }
        let raw_d = payload.d.map(RawValue::get).unwrap_or("null");
        let event = match payload.t {
            Some("READY") => {
                self.sent_members = None;
                match serde_json::from_str::<ReadyPayload>(raw_d) {
                    Ok(ready) => {
                        if let Some(mut user) = ready.user {
                            // READY is a full account snapshot, USER_UPDATE can be partial.
                            user.traits.get_or_insert_default();
                            self.events
                                .unbounded_send(GatewayEvent::UserTraits(user))
                                .map_err(|_| Disconnect::Stop)?;
                        }
                        if let Some(session_id) = ready.session_id {
                            self.resume = Some(session_id);
                        }
                        for guild in ready.guilds {
                            self.events
                                .unbounded_send(GatewayEvent::GuildVoiceStates(guild))
                                .map_err(|_| Disconnect::Stop)?;
                        }
                    }
                    Err(error) => eprintln!("gateway: skipped malformed READY: {error}"),
                }
                match serde_json::from_str::<SocialReady>(raw_d) {
                    Ok(ready) => self
                        .events
                        .unbounded_send(GatewayEvent::SocialReady(ready))
                        .map_err(|_| Disconnect::Stop)?,
                    Err(error) => eprintln!("gateway: skipped READY friends: {error}"),
                }
                // The voice connection ended with the previous session.
                if let Some(voice) = &mut self.voice {
                    voice.connection_id = None;
                    send(socket, voice_state(voice)).await?;
                }
                return self.session_started(socket, backoff).await;
            }
            Some("RESUMED") => return self.session_started(socket, backoff).await,
            Some("USER_UPDATE") => serde_json::from_str(raw_d).map(GatewayEvent::UserTraits),
            Some("RELATIONSHIP_ADD" | "RELATIONSHIP_UPDATE") => {
                serde_json::from_str(raw_d).map(GatewayEvent::RelationshipChanged)
            }
            Some("RELATIONSHIP_REMOVE") => serde_json::from_str(raw_d)
                .map(|Removed { id }| GatewayEvent::RelationshipRemoved(id)),
            Some("PRESENCE_UPDATE") => serde_json::from_str(raw_d)
                .map(|presence| GatewayEvent::PresencesChanged(vec![presence])),
            Some("PRESENCE_UPDATE_BULK") => serde_json::from_str::<PresenceBatch>(raw_d)
                .map(|batch| GatewayEvent::PresencesChanged(batch.presences)),
            Some("CHANNEL_CREATE" | "CHANNEL_UPDATE") => {
                serde_json::from_str(raw_d).map(GatewayEvent::PrivateChannelChanged)
            }
            Some("CHANNEL_DELETE") => {
                serde_json::from_str(raw_d).map(|Removed { id }| GatewayEvent::ChannelRemoved(id))
            }
            Some("GUILD_EMOJIS_UPDATE") => {
                serde_json::from_str(raw_d).map(GatewayEvent::GuildEmojis)
            }
            Some("GUILD_UPDATE") => serde_json::from_str(raw_d).map(GatewayEvent::GuildFeatures),
            Some("MESSAGE_CREATE") => serde_json::from_str(raw_d)
                .map(|message| GatewayEvent::Message(MessageEvent::Created(message))),
            Some("MESSAGE_UPDATE") => serde_json::from_str(raw_d)
                .map(|message| GatewayEvent::Message(MessageEvent::Edited(message))),
            Some("GUILD_MEMBER_LIST_UPDATE") => {
                serde_json::from_str(raw_d).map(GatewayEvent::MemberList)
            }
            Some("GUILD_MEMBERS_CHUNK") => {
                serde_json::from_str(raw_d).map(GatewayEvent::MembersChunk)
            }
            Some("MESSAGE_DELETE") => {
                serde_json::from_str(raw_d).map(|Deleted { id, channel_id }| {
                    GatewayEvent::Message(MessageEvent::Deleted { id, channel_id })
                })
            }
            Some("MESSAGE_REACTION_ADD") => {
                serde_json::from_str(raw_d).map(|one: OneReaction| reacted(one.into_event(true)))
            }
            Some("MESSAGE_REACTION_REMOVE") => {
                serde_json::from_str(raw_d).map(|one: OneReaction| reacted(one.into_event(false)))
            }
            Some("MESSAGE_REACTION_ADD_MANY") => {
                serde_json::from_str(raw_d).map(|many: ManyReactions| reacted(many.into()))
            }
            Some("MESSAGE_REACTION_REMOVE_ALL" | "MESSAGE_REACTION_REMOVE_EMOJI") => {
                serde_json::from_str(raw_d).map(|cleared: ClearedReactions| reacted(cleared.into()))
            }
            Some("GUILD_CREATE") => serde_json::from_str(raw_d).map(GatewayEvent::GuildVoiceStates),
            Some("VOICE_STATE_UPDATE") => serde_json::from_str(raw_d).map(GatewayEvent::VoiceState),
            Some("VOICE_SERVER_UPDATE") => {
                serde_json::from_str(raw_d).map(GatewayEvent::VoiceServer)
            }
            _ => return Ok(()),
        };
        let event = match event {
            Ok(event) => event,
            Err(error) => {
                eprintln!("gateway: skipped a malformed event: {error}");
                return Ok(());
            }
        };
        if let GatewayEvent::VoiceServer(server) = &event {
            self.voice_assigned(server, socket).await?;
        }
        let moved = match &event {
            GatewayEvent::VoiceState(state) => follow_move(&mut self.voice, state),
            _ => None,
        };
        self.events
            .unbounded_send(event)
            .map_err(|_| Disconnect::Stop)?;
        match moved {
            Some(channel) => self
                .events
                .unbounded_send(GatewayEvent::VoiceMoved(channel))
                .map_err(|_| Disconnect::Stop),
            None => Ok(()),
        }
    }

    fn refused(&self, d: Option<&RawValue>) -> Result<(), Disconnect> {
        let Ok(Refusal { code, message }) =
            serde_json::from_str(d.map(RawValue::get).unwrap_or("null"))
        else {
            eprintln!("gateway: skipped a malformed gateway error");
            return Ok(());
        };
        self.events
            .unbounded_send(GatewayEvent::VoiceRefused { code, message })
            .map_err(|_| Disconnect::Stop)
    }

    async fn voice_assigned(
        &mut self,
        server: &VoiceServer,
        socket: &mut Socket,
    ) -> Result<(), Disconnect> {
        let Some(voice) = &mut self.voice else {
            return Ok(());
        };
        if server
            .channel_id
            .as_ref()
            .is_some_and(|channel| *channel != voice.join.channel)
        {
            return Ok(());
        }
        let first = voice.connection_id.is_none();
        voice.connection_id = Some(server.connection_id.clone());
        if first && voice.join.flags != VoiceFlags::default() {
            send(socket, voice_state(voice)).await?;
        }
        Ok(())
    }

    async fn session_started(
        &mut self,
        socket: &mut Socket,
        backoff: &mut Duration,
    ) -> Result<(), Disconnect> {
        *backoff = MIN_BACKOFF;
        self.ready = true;
        if let Some(guild) = &self.focused {
            send(socket, focus(guild)).await?;
        }
        self.send_members(socket).await
    }

    async fn send_members(&mut self, socket: &mut Socket) -> Result<(), Disconnect> {
        let Some(guild) = &self.focused else {
            return Ok(());
        };
        if self.members.is_none() && self.sent_members.is_none() {
            return Ok(());
        }
        send(
            socket,
            member_list_subscription(guild, self.members.as_ref(), self.sent_members.as_ref()),
        )
        .await?;
        self.sent_members = self.members.as_ref().map(|(channel, _)| (*guild, *channel));
        Ok(())
    }
}

fn focus(guild: &GuildId) -> Value {
    json!({"op": 14, "d": {"subscriptions": {(guild.to_string()): {"active": true}}}})
}

fn member_list_subscription(
    guild: &GuildId,
    members: Option<&(ChannelId, Vec<MemberRange>)>,
    previous: Option<&(GuildId, ChannelId)>,
) -> Value {
    let mut subscriptions = json!({});
    if let Some((channel, ranges)) = members {
        subscriptions[guild.to_string()]["member_list_channels"][channel.to_string()] =
            json!(ranges);
    }
    // Fluxer merges this map. An empty range explicitly clears the old channel.
    if let Some((previous_guild, previous_channel)) = previous
        && (previous_guild != guild
            || members.is_none_or(|(channel, _)| channel != previous_channel))
    {
        subscriptions[previous_guild.to_string()]["member_list_channels"]
            [previous_channel.to_string()] = json!([]);
    }
    json!({"op": 14, "d": {"subscriptions": subscriptions}})
}

/// Follows a moderator moving or disconnecting our connection, and returns
/// where it went. Our own updates come back on the same channel, and a state
/// before the server assigned our connection id is someone else's.
fn follow_move(voice: &mut Option<Voice>, state: &VoiceState) -> Option<Option<ChannelId>> {
    let current = voice.as_mut()?;
    if current.connection_id.is_none() || state.connection_id != current.connection_id {
        return None;
    }
    match &state.channel_id {
        None => {
            *voice = None;
            Some(None)
        }
        Some(channel) if *channel != current.join.channel => {
            current.join.channel = *channel;
            // Streams of the old channel are gone.
            current.join.flags.watching = None;
            // The server answers the move with a new connection.
            current.connection_id = None;
            Some(Some(*channel))
        }
        Some(_) => None,
    }
}

fn request_members(guild: &GuildId, query: &str, nonce: &str) -> Value {
    json!({"op": 8, "d": {
        "guild_id": guild, "query": query, "limit": MEMBER_SEARCH_LIMIT,
        "presences": true, "nonce": nonce,
    }})
}

/// lemon talks, mutes, watches and streams its screen, but publishes no camera.
fn voice_state(voice: &Voice) -> Value {
    let VoiceJoin {
        guild,
        channel,
        flags,
        ..
    } = &voice.join;
    let watching = flags
        .watching
        .as_ref()
        .map(|connection_id| StreamKey::new(guild, channel, connection_id));
    json!({"op": 4, "d": {
        "guild_id": guild,
        "channel_id": channel,
        "connection_id": voice.connection_id,
        "self_mute": flags.self_mute,
        "self_deaf": flags.self_deaf,
        "self_video": false,
        "self_stream": flags.streaming,
        "viewer_stream_keys": watching.as_ref().map(StreamKey::as_str).as_slice(),
    }})
}

/// Before the server assigns a connection id, a null guild and channel end
/// every voice connection of this session, and lemon opens only one.
fn leave(voice: &Voice) -> Value {
    let guild = voice.connection_id.as_ref().map(|_| voice.join.guild);
    json!({"op": 4, "d": {
        "guild_id": guild,
        "channel_id": null,
        "connection_id": voice.connection_id,
        "self_mute": true,
        "self_deaf": true,
        "self_video": false,
        "self_stream": false,
        "viewer_stream_keys": [],
    }})
}
async fn send(socket: &mut Socket, payload: Value) -> Result<(), Disconnect> {
    socket
        .send(Frame::Text(payload.to_string().into()))
        .await
        .map_err(|error| Disconnect::Retry(error.to_string()))
}

async fn next_text(
    socket: &mut Socket,
) -> Result<tokio_tungstenite::tungstenite::Utf8Bytes, Disconnect> {
    loop {
        let frame = match socket.next().await {
            Some(Ok(frame)) => frame,
            Some(Err(error)) => return Err(Disconnect::Retry(error.to_string())),
            None => return Err(Disconnect::Retry("connection closed".into())),
        };
        match frame {
            Frame::Text(text) => return Ok(text),
            Frame::Close(Some(close)) => {
                let code = u16::from(close.code);
                let reason = format!("closed with {code} {}", close.reason);
                return Err(if FATAL_CLOSES.contains(&code) {
                    Disconnect::Fatal(reason)
                } else if SESSION_CLOSES.contains(&code) {
                    Disconnect::Expired(reason)
                } else {
                    Disconnect::Retry(reason)
                });
            }
            Frame::Close(None) => return Err(Disconnect::Retry("connection closed".into())),
            _ => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::api::RelationshipKind;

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
        assert_eq!(channels[0].kind, super::super::ChannelKind::DirectMessage);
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
    fn switching_channels_and_hiding_unsubscribe_the_previous_channel() {
        let guild: GuildId = serde_json::from_value(json!("1")).unwrap();
        let channel = |id| serde_json::from_value::<ChannelId>(json!(id)).unwrap();
        let second = (channel("3"), vec![[0, 99]]);
        assert_eq!(
            member_list_subscription(&guild, Some(&second), Some(&(guild, channel("2")))),
            json!({"op": 14, "d": {"subscriptions": {"1": {
                "member_list_channels": {"2": [], "3": [[0, 99]]}
            }}}})
        );
        assert_eq!(
            member_list_subscription(&guild, None, Some(&(guild, second.0))),
            json!({"op": 14, "d": {"subscriptions": {"1": {
                "member_list_channels": {"3": []}
            }}}})
        );
    }

    #[test]
    fn member_search_asks_by_prefix_for_presences_with_a_nonce() {
        let guild: GuildId = serde_json::from_value(json!("1")).unwrap();
        assert_eq!(
            request_members(&guild, "am", "m3"),
            json!({"op": 8, "d": {
                "guild_id": "1", "query": "am", "limit": 25, "presences": true, "nonce": "m3",
            }})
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

    fn voice(connection_id: Option<&str>, watching: Option<&str>) -> Voice {
        Voice {
            join: VoiceJoin {
                id: JoinId(0),
                guild: serde_json::from_value(json!("1")).unwrap(),
                channel: serde_json::from_value(json!("2")).unwrap(),
                flags: VoiceFlags {
                    watching: watching.map(str::to_owned),
                    ..VoiceFlags::default()
                },
            },
            connection_id: connection_id.map(str::to_owned),
        }
    }

    fn state(connection_id: &str, channel_id: Option<&str>) -> VoiceState {
        serde_json::from_value(json!({
            "guild_id": "1", "channel_id": channel_id, "connection_id": connection_id,
        }))
        .unwrap()
    }

    #[test]
    fn a_moderator_move_follows_the_new_channel_and_waits_for_its_server() {
        let mut current = Some(voice(Some("me"), Some("them")));
        let moved = follow_move(&mut current, &state("me", Some("3")));
        assert_eq!(
            moved,
            Some(Some(serde_json::from_value(json!("3")).unwrap()))
        );
        let current = current.unwrap();
        assert_eq!(current.join.channel, ChannelId::new(3));
        assert_eq!(current.join.flags.watching, None);
        assert_eq!(current.connection_id, None);
        // Updates now name the new channel, so they cannot rejoin the old one.
        assert_eq!(voice_state(&current)["d"]["channel_id"], "3");
    }

    #[test]
    fn a_moderator_disconnect_ends_the_voice_state() {
        let mut current = Some(voice(Some("me"), None));
        assert_eq!(follow_move(&mut current, &state("me", None)), Some(None));
        assert!(current.is_none());
    }

    #[test]
    fn others_and_our_own_echoes_are_not_moves() {
        let mut current = Some(voice(Some("me"), None));
        assert_eq!(follow_move(&mut current, &state("them", Some("3"))), None);
        assert_eq!(follow_move(&mut current, &state("them", None)), None);
        assert_eq!(follow_move(&mut current, &state("me", Some("2"))), None);
        assert_eq!(current.unwrap().join.channel, ChannelId::new(2));

        // The old connection's leave, echoed after joining elsewhere.
        let mut joining = Some(voice(None, None));
        assert_eq!(follow_move(&mut joining, &state("old", None)), None);
        assert!(joining.is_some());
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

    #[test]
    fn joining_publishes_only_the_mic() {
        let payload = voice_state(&voice(None, None));
        assert_eq!(
            payload,
            json!({"op": 4, "d": {
                "guild_id": "1", "channel_id": "2", "connection_id": null,
                "self_mute": false, "self_deaf": false, "self_video": false,
                "self_stream": false, "viewer_stream_keys": [],
            }})
        );
    }

    #[test]
    fn watching_names_the_stream_key() {
        let payload = voice_state(&voice(Some("me"), Some("them")));
        assert_eq!(payload["d"]["connection_id"], "me");
        assert_eq!(payload["d"]["viewer_stream_keys"], json!(["1:2:them"]));
    }

    #[test]
    fn streaming_sets_self_stream() {
        let mut streaming = voice(Some("me"), None);
        streaming.join.flags.streaming = true;
        assert_eq!(voice_state(&streaming)["d"]["self_stream"], true);
    }

    #[test]
    fn leaving_targets_the_connection_once_known() {
        let known = leave(&voice(Some("me"), Some("them")));
        assert_eq!(known["d"]["guild_id"], "1");
        assert_eq!(known["d"]["channel_id"], Value::Null);
        assert_eq!(known["d"]["connection_id"], "me");
        assert_eq!(known["d"]["viewer_stream_keys"], json!([]));

        let pending = leave(&voice(None, None));
        assert_eq!(pending["d"]["guild_id"], Value::Null);
        assert_eq!(pending["d"]["connection_id"], Value::Null);
    }
}

#[cfg(test)]
mod bench {
    use std::hint::black_box;
    use std::time::Instant;

    use serde_json::{json, value::RawValue};
    use str0m::format::Codec;

    use super::{Message, Payload, ReadyPayload};
    use crate::settings::Settings;
    use crate::store::Store;
    use crate::voice::FrameCryptor;
    use crate::voice::types::TrackSid;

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
    fn gateway_and_webrtc_benchmark() {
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

        // 4. E2EE H.264 encrypt + decrypt (1,000 x 64 KB frames)
        let cryptor = FrameCryptor::from_shared_key(b"benchmark-room-secret-key").unwrap();
        let mut h264 = vec![0u8; 64 * 1024];
        h264[..6].copy_from_slice(&[0, 0, 0, 1, 0x65, 0x88]);
        for (i, b) in h264[6..].iter_mut().enumerate() {
            *b = ((i * 37 + 13) & 0xff) as u8;
        }
        let t_h264 = Instant::now();
        for i in 0..1_000u32 {
            let enc = cryptor.encrypt(Codec::H264, i * 1500, &h264).unwrap();
            let dec = cryptor.decrypt(Codec::H264, &enc).unwrap();
            black_box(dec.len());
        }
        let e2ee_h264_1k_ms = t_h264.elapsed().as_secs_f64() * 1e3;

        // 5. E2EE AV1 encrypt + decrypt (1,000 x 64 KB frames)
        let payload_len = 64 * 1024usize;
        let mut av1 = Vec::with_capacity(payload_len + 8);
        av1.push((6u8 << 3) | 0x02);
        av1.extend_from_slice(&[0x80, 0x80, 0x04]);
        for i in 0..payload_len {
            av1.push(((i * 53 + 7) & 0xff) as u8);
        }
        let t_av1 = Instant::now();
        for i in 0..1_000u32 {
            let enc = cryptor.encrypt(Codec::Av1, i * 1500, &av1).unwrap();
            let dec = cryptor.decrypt(Codec::Av1, &enc).unwrap();
            black_box(dec.len());
        }
        let e2ee_av1_1k_ms = t_av1.elapsed().as_secs_f64() * 1e3;

        // 6. TrackSid clone (1,000,000 clones)
        let sid = TrackSid::from("TR_VC_0123456789ABCDEF");
        let t_sid = Instant::now();
        for _ in 0..1_000_000 {
            black_box(sid.clone());
        }
        let track_sid_1m_ms = t_sid.elapsed().as_secs_f64() * 1e3;

        // 7. SQLite 50 settings saves on disk
        let dir = tempfile::tempdir().unwrap();
        let db_path = dir.path().join("bench.db");
        let settings = Settings::default();
        let sqlite_50_ms = tokio::runtime::Runtime::new().unwrap().block_on(async {
            let store = Store::open_at(&db_path).await.unwrap();
            let t = Instant::now();
            for _ in 0..50 {
                store.save_settings(&settings).await.unwrap();
            }
            t.elapsed().as_secs_f64() * 1e3
        });

        println!(
            "BENCH {{\"ready_10_ms\":{:.3},\"ignored_10k_ms\":{:.3},\"messages_5k_ms\":{:.3},\"e2ee_h264_1k_ms\":{:.3},\"e2ee_av1_1k_ms\":{:.3},\"track_sid_1m_ms\":{:.3},\"sqlite_50_ms\":{:.3}}}",
            ready_10_ms,
            ignored_10k_ms,
            messages_5k_ms,
            e2ee_h264_1k_ms,
            e2ee_av1_1k_ms,
            track_sid_1m_ms,
            sqlite_50_ms,
        );
    }
}
