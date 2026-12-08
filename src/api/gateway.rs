use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;

use futures::channel::mpsc::{self, UnboundedReceiver, UnboundedSender};
use futures::{SinkExt as _, StreamExt as _};
use serde::Deserialize;
use serde_json::{Value, json};
use tokio::net::TcpStream;
use tokio::task::JoinHandle;
use tokio::time::{Instant, interval_at};
use tokio_tungstenite::tungstenite::Message as Frame;
use tokio_tungstenite::{MaybeTlsStream, WebSocketStream, connect_async};

use super::models::{ChannelId, GuildId, Message, MessageId, StreamKey, UserId, VoiceState};
use super::{MemberListUpdate, MemberRange, MembersChunk, Session};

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
    Message(MessageEvent),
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
}

impl MessageEvent {
    pub fn channel_id(&self) -> &ChannelId {
        match self {
            Self::Created(message) | Self::Edited(message) => &message.channel_id,
            Self::Deleted { channel_id, .. } => channel_id,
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
    pub fn connect(session: &Session) -> (Self, UnboundedReceiver<GatewayEvent>) {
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
        let task = crate::runtime::RUNTIME.spawn(connection.run(command_requests));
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
                guild: self.guild.clone(),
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
struct Payload {
    op: u8,
    #[serde(default)]
    d: Value,
    s: Option<u64>,
    t: Option<String>,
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

#[derive(Deserialize)]
struct Ready {
    session_id: String,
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

/// A guild in READY or GUILD_CREATE, reduced to its voice states.
#[derive(Deserialize)]
pub struct GuildVoiceStates {
    pub id: GuildId,
    // READY and GUILD_CREATE nest guild fields; GUILD_UPDATE sends them flat.
    pub properties: Option<GuildProperties>,
    #[serde(default)]
    pub voice_states: Vec<VoiceState>,
}

#[derive(Deserialize)]
pub struct GuildProperties {
    pub features: Option<Vec<String>>,
}

#[derive(Deserialize)]
struct ReadyGuilds {
    guilds: Vec<GuildVoiceStates>,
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
        let hello = match next_payload(&mut socket).await {
            Ok(payload) if payload.op == 10 => payload,
            Ok(payload) => {
                return Disconnect::Retry(format!("expected hello, got op {}", payload.op));
            }
            Err(disconnect) => return disconnect,
        };
        let Ok(Hello { heartbeat_interval }) = serde_json::from_value(hello.d) else {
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
                payload = next_payload(&mut socket) => {
                    let payload = match payload {
                        Ok(payload) => payload,
                        Err(disconnect) => return disconnect,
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
        payload: Payload,
        socket: &mut Socket,
        backoff: &mut Duration,
    ) -> Result<(), Disconnect> {
        if payload.s.is_some() {
            self.seq = payload.s;
        }
        let event = match payload.t.as_deref() {
            Some("READY") => {
                self.sent_members = None;
                if let Some(user) = payload.d.get("user")
                    && let Ok(mut user) = UserTraits::deserialize(user)
                {
                    // READY is a full account snapshot, USER_UPDATE can be partial.
                    user.traits.get_or_insert_default();
                    self.events
                        .unbounded_send(GatewayEvent::UserTraits(user))
                        .map_err(|_| Disconnect::Stop)?;
                }
                if let Ok(Ready { session_id }) = Ready::deserialize(&payload.d) {
                    self.resume = Some(session_id);
                }
                match ReadyGuilds::deserialize(&payload.d) {
                    Ok(ready) => {
                        for guild in ready.guilds {
                            self.events
                                .unbounded_send(GatewayEvent::GuildVoiceStates(guild))
                                .map_err(|_| Disconnect::Stop)?;
                        }
                    }
                    Err(error) => eprintln!("gateway: skipped READY voice states: {error}"),
                }
                // The voice connection ended with the previous session.
                if let Some(voice) = &mut self.voice {
                    voice.connection_id = None;
                    send(socket, voice_state(voice)).await?;
                }
                return self.session_started(socket, backoff).await;
            }
            Some("RESUMED") => return self.session_started(socket, backoff).await,
            Some("USER_UPDATE") => serde_json::from_value(payload.d).map(GatewayEvent::UserTraits),
            Some("GUILD_UPDATE") => {
                serde_json::from_value(payload.d).map(GatewayEvent::GuildFeatures)
            }
            Some("MESSAGE_CREATE") => serde_json::from_value(payload.d)
                .map(|message| GatewayEvent::Message(MessageEvent::Created(message))),
            Some("MESSAGE_UPDATE") => serde_json::from_value(payload.d)
                .map(|message| GatewayEvent::Message(MessageEvent::Edited(message))),
            Some("GUILD_MEMBER_LIST_UPDATE") => {
                serde_json::from_value(payload.d).map(GatewayEvent::MemberList)
            }
            Some("GUILD_MEMBERS_CHUNK") => {
                serde_json::from_value(payload.d).map(GatewayEvent::MembersChunk)
            }
            Some("MESSAGE_DELETE") => {
                serde_json::from_value(payload.d).map(|Deleted { id, channel_id }| {
                    GatewayEvent::Message(MessageEvent::Deleted { id, channel_id })
                })
            }
            Some("GUILD_CREATE") => {
                serde_json::from_value(payload.d).map(GatewayEvent::GuildVoiceStates)
            }
            Some("VOICE_STATE_UPDATE") => {
                serde_json::from_value(payload.d).map(GatewayEvent::VoiceState)
            }
            Some("VOICE_SERVER_UPDATE") => {
                serde_json::from_value(payload.d).map(GatewayEvent::VoiceServer)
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

    fn refused(&self, d: Value) -> Result<(), Disconnect> {
        let Ok(Refusal { code, message }) = serde_json::from_value(d) else {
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
        self.sent_members = self
            .members
            .as_ref()
            .map(|(channel, _)| (guild.clone(), channel.clone()));
        Ok(())
    }
}

fn focus(guild: &GuildId) -> Value {
    json!({"op": 14, "d": {"subscriptions": {guild.as_str(): {"active": true}}}})
}

fn member_list_subscription(
    guild: &GuildId,
    members: Option<&(ChannelId, Vec<MemberRange>)>,
    previous: Option<&(GuildId, ChannelId)>,
) -> Value {
    let mut subscriptions = json!({});
    if let Some((channel, ranges)) = members {
        subscriptions[guild.as_str()]["member_list_channels"][channel.as_str()] = json!(ranges);
    }
    // Fluxer merges this map. An empty range explicitly clears the old channel.
    if let Some((previous_guild, previous_channel)) = previous
        && (previous_guild != guild
            || members.is_none_or(|(channel, _)| channel != previous_channel))
    {
        subscriptions[previous_guild.as_str()]["member_list_channels"][previous_channel.as_str()] =
            json!([]);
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
            current.join.channel = channel.clone();
            // Streams of the old channel are gone.
            current.join.flags.watching = None;
            // The server answers the move with a new connection.
            current.connection_id = None;
            Some(Some(channel.clone()))
        }
        Some(_) => None,
    }
}

fn request_members(guild: &GuildId, query: &str, nonce: &str) -> Value {
    json!({"op": 8, "d": {
        "guild_id": guild.as_str(), "query": query, "limit": MEMBER_SEARCH_LIMIT,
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
        "guild_id": guild.as_str(),
        "channel_id": channel.as_str(),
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
    let guild = voice
        .connection_id
        .as_ref()
        .map(|_| voice.join.guild.as_str());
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

async fn next_payload(socket: &mut Socket) -> Result<Payload, Disconnect> {
    loop {
        let frame = match socket.next().await {
            Some(Ok(frame)) => frame,
            Some(Err(error)) => return Err(Disconnect::Retry(error.to_string())),
            None => return Err(Disconnect::Retry("connection closed".into())),
        };
        match frame {
            Frame::Text(text) => {
                return serde_json::from_str(&text)
                    .map_err(|error| Disconnect::Retry(format!("malformed payload: {error}")));
            }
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

    #[test]
    fn switching_channels_and_hiding_unsubscribe_the_previous_channel() {
        let guild: GuildId = serde_json::from_value(json!("1")).unwrap();
        let channel = |id| serde_json::from_value::<ChannelId>(json!(id)).unwrap();
        let second = (channel("3"), vec![[0, 99]]);
        assert_eq!(
            member_list_subscription(&guild, Some(&second), Some(&(guild.clone(), channel("2")))),
            json!({"op": 14, "d": {"subscriptions": {"1": {
                "member_list_channels": {"2": [], "3": [[0, 99]]}
            }}}})
        );
        assert_eq!(
            member_list_subscription(&guild, None, Some(&(guild.clone(), second.0))),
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
        assert_eq!(chunk.nonce.as_deref(), Some("m3"));
        let members: Vec<_> = chunk
            .into_members()
            .into_iter()
            .map(|member| {
                let status = member.presence.and_then(|presence| presence.status);
                (member.user.id.as_str().to_owned(), member.nick, status)
            })
            .collect();
        assert_eq!(
            members,
            [
                (
                    "7".to_owned(),
                    Some("Ame".to_owned()),
                    Some("idle".to_owned())
                ),
                ("8".to_owned(), None, None),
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
        assert_eq!(current.join.channel.as_str(), "3");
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
        assert_eq!(current.unwrap().join.channel.as_str(), "2");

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
        assert_eq!(server.channel_id.as_ref().map(ChannelId::as_str), Some("2"));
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
