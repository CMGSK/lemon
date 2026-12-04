use std::time::Duration;

use futures::channel::mpsc::{self, UnboundedReceiver, UnboundedSender};
use futures::{SinkExt as _, StreamExt as _};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use tokio::net::TcpStream;
use tokio::task::JoinHandle;
use tokio::time::{Instant, interval_at};
use tokio_tungstenite::tungstenite::Message as Frame;
use tokio_tungstenite::{MaybeTlsStream, WebSocketStream, connect_async};

use super::Session;
use super::models::{ChannelId, GuildId, Message, MessageId};

const MIN_BACKOFF: Duration = Duration::from_secs(1);
const MAX_BACKOFF: Duration = Duration::from_secs(30);
/// Close codes after which reconnecting would fail the same way: bad token,
/// bad shard, sharding required, unsupported API version.
const FATAL_CLOSES: [u16; 4] = [4004, 4010, 4011, 4012];
/// Close codes that end the session, so the next connection identifies anew.
const SESSION_CLOSES: [u16; 2] = [4007, 4009];

pub enum GatewayEvent {
    Message(MessageEvent),
    Voice(VoiceEvent),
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

pub enum VoiceEvent {
    /// Where to connect for a voice channel this session joined.
    Grant(VoiceGrant),
    /// The server turned down a join or update.
    Refused { code: String, message: String },
}

#[derive(Debug, Deserialize)]
pub struct VoiceGrant {
    pub connection_id: String,
    pub channel_id: ChannelId,
    /// Absent for a direct message call.
    pub guild_id: Option<GuildId>,
    /// LiveKit URL and token, absent on a peer-to-peer grant.
    pub endpoint: Option<String>,
    pub token: Option<String>,
    /// Set when the channel encrypts its media.
    pub e2ee_key: Option<String>,
}

#[derive(Deserialize)]
struct Refusal {
    code: String,
    message: String,
}

/// Opcode 4. Flags left out, like `self_mute`, count as false.
#[derive(Debug, Serialize)]
pub struct VoiceStateUpdate {
    pub guild_id: Option<GuildId>,
    /// `None` leaves.
    pub channel_id: Option<ChannelId>,
    /// `None` opens a new connection; set, it updates or leaves that one.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub connection_id: Option<String>,
}

/// Sends voice state updates; a join is answered with a [`VoiceEvent`].
#[derive(Clone)]
pub struct VoiceStateSender(UnboundedSender<Command>);

impl VoiceStateSender {
    pub fn send(&self, update: VoiceStateUpdate) {
        self.0.unbounded_send(Command::VoiceState(update)).ok();
    }
}

enum Command {
    Focus(GuildId),
    VoiceState(VoiceStateUpdate),
}

pub struct Gateway {
    commands: UnboundedSender<Command>,
    task: JoinHandle<()>,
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
            focused: None,
        };
        let task = crate::runtime::RUNTIME.spawn(connection.run(command_requests));
        (Self { commands, task }, received)
    }

    /// Large guilds only send events to sessions that say they are looking
    /// at them.
    pub fn focus_guild(&self, guild: GuildId) {
        self.commands.unbounded_send(Command::Focus(guild)).ok();
    }

    pub fn voice_states(&self) -> VoiceStateSender {
        VoiceStateSender(self.commands.clone())
    }
}

impl Drop for Gateway {
    fn drop(&mut self) {
        self.task.abort();
    }
}

type Socket = WebSocketStream<MaybeTlsStream<TcpStream>>;

struct Connection {
    url: String,
    token: String,
    events: UnboundedSender<GatewayEvent>,
    resume: Option<String>,
    seq: Option<u64>,
    focused: Option<GuildId>,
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
struct Hello {
    heartbeat_interval: u64,
}

#[derive(Deserialize)]
struct Ready {
    session_id: String,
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
                command = commands.next() => {
                    let request = match command {
                        Some(Command::Focus(guild)) => {
                            let request = focus(&guild);
                            self.focused = Some(guild);
                            request
                        }
                        Some(Command::VoiceState(update)) => json!({"op": 4, "d": update}),
                        None => return Disconnect::Stop,
                    };
                    if let Err(disconnect) = send(&mut socket, request).await {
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

    async fn handshake(&self, socket: &mut Socket) -> Result<(), Disconnect> {
        let payload = match &self.resume {
            Some(session_id) => json!({"op": 6, "d": {
                "token": self.token, "session_id": session_id, "seq": self.seq,
            }}),
            None => json!({"op": 2, "d": {
                "token": self.token,
                "properties": {"os": std::env::consts::OS, "browser": "lemon", "device": "desktop"},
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
                if let Ok(Ready { session_id }) = serde_json::from_value(payload.d) {
                    self.resume = Some(session_id);
                }
                return self.session_started(socket, backoff).await;
            }
            Some("RESUMED") => return self.session_started(socket, backoff).await,
            Some("MESSAGE_CREATE") => serde_json::from_value(payload.d)
                .map(|message| GatewayEvent::Message(MessageEvent::Created(message))),
            Some("MESSAGE_UPDATE") => serde_json::from_value(payload.d)
                .map(|message| GatewayEvent::Message(MessageEvent::Edited(message))),
            Some("MESSAGE_DELETE") => {
                serde_json::from_value(payload.d).map(|Deleted { id, channel_id }| {
                    GatewayEvent::Message(MessageEvent::Deleted { id, channel_id })
                })
            }
            Some("VOICE_SERVER_UPDATE") => serde_json::from_value(payload.d)
                .map(|grant| GatewayEvent::Voice(VoiceEvent::Grant(grant))),
            _ => return Ok(()),
        };
        match event {
            Ok(event) => self
                .events
                .unbounded_send(event)
                .map_err(|_| Disconnect::Stop),
            Err(error) => {
                eprintln!("gateway: skipped a malformed event: {error}");
                Ok(())
            }
        }
    }

    fn refused(&self, d: Value) -> Result<(), Disconnect> {
        let Ok(Refusal { code, message }) = serde_json::from_value(d) else {
            eprintln!("gateway: skipped a malformed gateway error");
            return Ok(());
        };
        self.events
            .unbounded_send(GatewayEvent::Voice(VoiceEvent::Refused { code, message }))
            .map_err(|_| Disconnect::Stop)
    }

    async fn session_started(
        &self,
        socket: &mut Socket,
        backoff: &mut Duration,
    ) -> Result<(), Disconnect> {
        *backoff = MIN_BACKOFF;
        match &self.focused {
            Some(guild) => send(socket, focus(guild)).await,
            None => Ok(()),
        }
    }
}

fn focus(guild: &GuildId) -> Value {
    json!({"op": 14, "d": {"subscriptions": {guild.as_str(): {"active": true}}}})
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
    use serde_json::json;

    use super::*;

    fn id<T: serde::de::DeserializeOwned>(id: &str) -> T {
        serde_json::from_value(json!(id)).expect("id")
    }

    #[test]
    fn a_join_opens_a_connection_and_a_leave_names_it() {
        let join = VoiceStateUpdate {
            guild_id: id("1"),
            channel_id: id("2"),
            connection_id: None,
        };
        let leave = VoiceStateUpdate {
            guild_id: id("1"),
            channel_id: None,
            connection_id: Some("c1".into()),
        };
        assert_eq!(
            serde_json::to_value(join).expect("join"),
            json!({"guild_id": "1", "channel_id": "2"})
        );
        assert_eq!(
            serde_json::to_value(leave).expect("leave"),
            json!({"guild_id": "1", "channel_id": null, "connection_id": "c1"})
        );
    }
}
