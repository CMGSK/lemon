//! One gateway session: connects, identifies or resumes, heartbeats, applies
//! commands and forwards events, reconnecting with backoff.

use std::collections::VecDeque;
use std::time::Duration;

use futures::{SinkExt as _, StreamExt as _};
use serde_json::{Value, json, value::RawValue};
use tokio::net::TcpStream;
use tokio::sync::mpsc::{self, error::TrySendError};
use tokio::sync::watch;
use tokio::time::{Instant, interval_at, timeout};
use tokio_tungstenite::tungstenite::Message as Frame;
use tokio_tungstenite::{MaybeTlsStream, WebSocketStream, connect_async};

use fluxer_model::{
    ChannelId, ClearedReactions, GuildId, ManyReactions, MemberRange, OneReaction, VoiceState,
};

use super::inbound::{
    ChangedMember, ChangedRole, ChannelBatch, Deleted, DeletedBatch, GatewayEvent, Hello,
    LostGuild, MessageEvent, Payload, PresenceBatch, ReadyPayload, Refusal, Removed,
    RemovedChannel, RemovedRole, RoleBatch, SocialReady, VoiceServer, channel_changed, reacted,
};
use super::outbound::{focus, leave, member_list_subscription, request_members, voice_state};
use super::wanted::{Command, Wanted};
use super::{VoiceFlags, VoiceJoin};

const MIN_BACKOFF: Duration = Duration::from_secs(1);
const MAX_BACKOFF: Duration = Duration::from_secs(30);
/// How long a server may take to accept a connection and say hello. Until
/// then no heartbeat runs that would notice a dead one.
const HELLO_TIMEOUT: Duration = Duration::from_secs(20);
/// Close codes after which reconnecting would fail the same way: bad token,
/// bad shard, sharding required, unsupported API version.
const FATAL_CLOSES: [u16; 4] = [4004, 4010, 4011, 4012];
/// Close codes that end the session, so the next connection identifies anew.
const SESSION_CLOSES: [u16; 2] = [4007, 4009];

/// Where each connection attempt goes.
pub(super) enum Endpoint {
    Url(String),
    /// Hands the server end of each connection to a test, so paused tokio
    /// time only moves once every task waits.
    #[cfg(test)]
    Memory(futures::channel::mpsc::UnboundedSender<tokio::io::DuplexStream>),
}

#[cfg_attr(
    test,
    expect(
        clippy::large_enum_variant,
        reason = "one socket per connection, and only tests build the small variant"
    )
)]
enum Socket {
    Network(WebSocketStream<MaybeTlsStream<TcpStream>>),
    #[cfg(test)]
    Memory(WebSocketStream<tokio::io::DuplexStream>),
}

impl Endpoint {
    async fn open(&self) -> Result<Socket, Disconnect> {
        let retry =
            |error: tokio_tungstenite::tungstenite::Error| Disconnect::Retry(error.to_string());
        match self {
            Self::Url(url) => connect_async(url)
                .await
                .map(|(socket, _)| Socket::Network(socket))
                .map_err(retry),
            #[cfg(test)]
            Self::Memory(server) => {
                let (ours, theirs) = tokio::io::duplex(64 * 1024);
                server
                    .unbounded_send(theirs)
                    .map_err(|_| Disconnect::Stop)?;
                tokio_tungstenite::client_async("ws://memory", ours)
                    .await
                    .map(|(socket, _)| Socket::Memory(socket))
                    .map_err(retry)
            }
        }
    }
}

impl Socket {
    async fn send(&mut self, frame: Frame) -> Result<(), tokio_tungstenite::tungstenite::Error> {
        match self {
            Self::Network(socket) => socket.send(frame).await,
            #[cfg(test)]
            Self::Memory(socket) => socket.send(frame).await,
        }
    }

    async fn next(&mut self) -> Option<Result<Frame, tokio_tungstenite::tungstenite::Error>> {
        match self {
            Self::Network(socket) => socket.next().await,
            #[cfg(test)]
            Self::Memory(socket) => socket.next().await,
        }
    }
}

pub(super) struct Connection {
    endpoint: Endpoint,
    token: String,
    events: mpsc::Sender<GatewayEvent>,
    /// Events the full channel could not take yet. While any wait here the
    /// connection reads nothing more from the socket.
    outbox: VecDeque<GatewayEvent>,
    /// What the server was last asked for.
    applied: Wanted,
    resume: Option<String>,
    seq: Option<u64>,
    /// Commands wait until the server has answered IDENTIFY or RESUME.
    ready: bool,
    focused: Option<GuildId>,
    members: Option<(ChannelId, Vec<MemberRange>)>,
    sent_members: Option<(GuildId, ChannelId)>,
    voice: Option<Voice>,
}

pub(super) struct Voice {
    pub(super) join: VoiceJoin,
    /// Known once the server answers the join with a voice server.
    pub(super) connection_id: Option<String>,
}

enum Disconnect {
    Retry(String),
    Expired(String),
    Fatal(String),
    Stop,
}

impl Connection {
    pub(super) fn new(
        endpoint: Endpoint,
        token: String,
        events: mpsc::Sender<GatewayEvent>,
    ) -> Self {
        Self {
            endpoint,
            token,
            events,
            outbox: VecDeque::new(),
            applied: Wanted::default(),
            resume: None,
            seq: None,
            ready: false,
            focused: None,
            members: None,
            sent_members: None,
            voice: None,
        }
    }

    pub(super) async fn run(mut self, mut wanted: watch::Receiver<Wanted>) {
        let mut backoff = MIN_BACKOFF;
        loop {
            let disconnect = self.connect_once(&mut wanted, &mut backoff).await;
            // Events read before the connection ended still reach the app.
            if !matches!(disconnect, Disconnect::Stop) && self.deliver_outbox().await.is_err() {
                return;
            }
            match disconnect {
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

    /// Hands an event to the app, or holds it while the app is behind.
    fn emit(&mut self, event: GatewayEvent) -> Result<(), Disconnect> {
        if !self.outbox.is_empty() {
            self.outbox.push_back(event);
            return Ok(());
        }
        match self.events.try_send(event) {
            Ok(()) => Ok(()),
            Err(TrySendError::Full(event)) => {
                self.outbox.push_back(event);
                Ok(())
            }
            Err(TrySendError::Closed(_)) => Err(Disconnect::Stop),
        }
    }

    async fn deliver_outbox(&mut self) -> Result<(), Disconnect> {
        while let Some(event) = self.outbox.pop_front() {
            self.events
                .send(event)
                .await
                .map_err(|_| Disconnect::Stop)?;
        }
        Ok(())
    }

    async fn connect_once(
        &mut self,
        wanted: &mut watch::Receiver<Wanted>,
        backoff: &mut Duration,
    ) -> Disconnect {
        self.ready = false;
        let greeting = async {
            let mut socket = self.endpoint.open().await?;
            let hello = next_text(&mut socket).await?;
            Ok((socket, hello))
        };
        let (mut socket, hello_text) = match timeout(HELLO_TIMEOUT, greeting).await {
            Ok(Ok(greeted)) => greeted,
            Ok(Err(disconnect)) => return disconnect,
            Err(_) => return Disconnect::Retry("no hello from the server".into()),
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
        // Whether reading paused since the last heartbeat. Its ack may then
        // still wait unread behind events the app has not taken.
        let mut paused = false;
        // A permit borrows its sender, and the branches need `self`.
        let events = self.events.clone();
        loop {
            paused |= !self.outbox.is_empty();
            tokio::select! {
                _ = heartbeat.tick() => {
                    if !acked && !paused {
                        return Disconnect::Retry("heartbeat went unanswered".into());
                    }
                    acked = false;
                    paused = !self.outbox.is_empty();
                    if let Err(disconnect) = self.heartbeat(&mut socket).await {
                        return disconnect;
                    }
                }
                permit = events.reserve(), if !self.outbox.is_empty() => {
                    let Ok(permit) = permit else { return Disconnect::Stop };
                    permit.send(self.outbox.pop_front().expect("the outbox has an event"));
                }
                changed = wanted.changed(), if self.ready => {
                    if changed.is_err() {
                        return Disconnect::Stop;
                    }
                    let next = wanted.borrow_and_update().clone();
                    let commands = self.applied.commands_to(&next);
                    // Set first: a failed send reconnects, and the new session
                    // restores the connection state these commands changed.
                    self.applied = next;
                    for command in commands {
                        if let Err(disconnect) = self.apply(command, &mut socket).await {
                            return disconnect;
                        }
                    }
                }
                text = next_text(&mut socket), if self.outbox.is_empty() => {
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
            Command::RequestMembers(search) => {
                send(
                    socket,
                    request_members(&search.guild, &search.query, &search.nonce),
                )
                .await
            }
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
                            self.emit(GatewayEvent::UserTraits(user))?;
                        }
                        if let Some(session_id) = ready.session_id {
                            self.resume = Some(session_id);
                        }
                        for guild in ready.guilds {
                            self.emit(GatewayEvent::GuildVoiceStates(guild))?;
                        }
                    }
                    Err(error) => eprintln!("gateway: skipped malformed READY: {error}"),
                }
                match serde_json::from_str::<SocialReady>(raw_d) {
                    Ok(ready) => self.emit(GatewayEvent::SocialReady(ready))?,
                    Err(error) => eprintln!("gateway: skipped READY friends: {error}"),
                }
                self.emit(GatewayEvent::SessionStarted)?;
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
                serde_json::from_str(raw_d).map(channel_changed)
            }
            Some("CHANNEL_UPDATE_BULK") => {
                serde_json::from_str::<ChannelBatch>(raw_d).map(Into::into)
            }
            Some("CHANNEL_DELETE") => serde_json::from_str::<RemovedChannel>(raw_d).map(Into::into),
            Some("GUILD_ROLE_CREATE" | "GUILD_ROLE_UPDATE") => {
                serde_json::from_str::<ChangedRole>(raw_d).map(Into::into)
            }
            Some("GUILD_ROLE_UPDATE_BULK") => {
                serde_json::from_str::<RoleBatch>(raw_d).map(Into::into)
            }
            Some("GUILD_ROLE_DELETE") => serde_json::from_str::<RemovedRole>(raw_d).map(Into::into),
            Some("GUILD_MEMBER_UPDATE") => {
                serde_json::from_str::<ChangedMember>(raw_d).map(Into::into)
            }
            Some("GUILD_EMOJIS_UPDATE") => {
                serde_json::from_str(raw_d).map(GatewayEvent::GuildEmojis)
            }
            Some("GUILD_UPDATE") => serde_json::from_str(raw_d).map(GatewayEvent::GuildFeatures),
            Some("GUILD_DELETE") => match serde_json::from_str::<LostGuild>(raw_d) {
                // Down for now: a GUILD_CREATE follows once it is back.
                Ok(guild) if guild.unavailable == Some(true) => return Ok(()),
                guild => guild.map(|guild| GatewayEvent::GuildRemoved(guild.id)),
            },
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
            Some("MESSAGE_DELETE_BULK") => match serde_json::from_str::<DeletedBatch>(raw_d) {
                Ok(DeletedBatch { ids, channel_id }) => {
                    for id in ids {
                        let deleted = MessageEvent::Deleted { id, channel_id };
                        self.emit(GatewayEvent::Message(deleted))?;
                    }
                    return Ok(());
                }
                Err(error) => Err(error),
            },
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
        self.emit(event)?;
        match moved {
            Some(channel) => self.emit(GatewayEvent::VoiceMoved(channel)),
            None => Ok(()),
        }
    }

    fn refused(&mut self, d: Option<&RawValue>) -> Result<(), Disconnect> {
        let Ok(Refusal { code, message }) =
            serde_json::from_str(d.map(RawValue::get).unwrap_or("null"))
        else {
            eprintln!("gateway: skipped a malformed gateway error");
            return Ok(());
        };
        self.emit(GatewayEvent::VoiceRefused { code, message })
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
pub(super) mod tests {
    use super::*;
    use crate::gateway::JoinId;

    pub(crate) fn voice(connection_id: Option<&str>, watching: Option<&str>) -> Voice {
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
}
