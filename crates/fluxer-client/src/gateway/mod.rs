//! The gateway handle: one live connection to the server, its events, and
//! the commands that steer it.

use std::sync::atomic::{AtomicU64, Ordering};

use futures::channel::mpsc::{self, UnboundedReceiver, UnboundedSender};
use tokio::task::JoinHandle;

use fluxer_model::{ChannelId, GuildId, MemberRange};

use super::Session;
use connection::{Connection, Endpoint};

mod connection;
mod inbound;
mod outbound;
#[cfg(test)]
mod tests;

pub use inbound::{GatewayEvent, MessageEvent, VoiceServer};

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
        Self::start(
            Endpoint::Url(format!("{}?v=1&encoding=json", session.gateway_url())),
            session.token().to_owned(),
            runtime,
        )
    }

    fn start(
        endpoint: Endpoint,
        token: String,
        runtime: &tokio::runtime::Handle,
    ) -> (Self, UnboundedReceiver<GatewayEvent>) {
        let (events, received) = mpsc::unbounded();
        let (commands, command_requests) = mpsc::unbounded();
        let connection = Connection::new(endpoint, token, events);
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
