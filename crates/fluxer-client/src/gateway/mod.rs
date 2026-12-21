//! The gateway handle: one live connection to the server, its events, and
//! what the app wants from it.

use std::sync::atomic::{AtomicU64, Ordering};

use tokio::sync::{mpsc, watch};
use tokio::task::JoinHandle;

use fluxer_model::{ChannelId, GuildId, MemberRange};

use crate::Session;
use connection::{Connection, Endpoint};
use wanted::{Search, Wanted};

mod connection;
mod inbound;
mod outbound;
#[cfg(test)]
mod tests;
mod wanted;

pub use inbound::{GatewayEvent, MessageEvent, VoiceServer};

/// Events parsed ahead of the app. When the app falls behind, the
/// connection stops reading the socket instead of queueing more.
const EVENT_BUFFER: usize = 256;

pub struct Gateway {
    wanted: watch::Sender<Wanted>,
    joins: AtomicU64,
    task: JoinHandle<()>,
}

/// Tells one [`VoiceSession`] apart from the next. A moderator can move a
/// join to another channel, so the channel cannot.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct JoinId(u64);

#[derive(Clone)]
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
    ) -> (Self, mpsc::Receiver<GatewayEvent>) {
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
    ) -> (Self, mpsc::Receiver<GatewayEvent>) {
        let (events, received) = mpsc::channel(EVENT_BUFFER);
        let (wanted, watched) = watch::channel(Wanted::default());
        let connection = Connection::new(endpoint, token, events);
        let task = runtime.spawn(connection.run(watched));
        let joins = AtomicU64::new(0);
        (
            Self {
                wanted,
                joins,
                task,
            },
            received,
        )
    }

    /// Large guilds only send events to sessions that say they are looking
    /// at them. Focusing drops the member list subscription.
    pub fn focus_guild(&self, guild: GuildId) {
        self.wanted.send_modify(|wanted| {
            wanted.focus = Some(guild);
            wanted.members = None;
        });
    }

    pub fn subscribe_members(&self, members: Option<(ChannelId, Vec<MemberRange>)>) {
        self.wanted.send_modify(|wanted| wanted.members = members);
    }

    pub fn member_search(&self, guild: GuildId) -> MemberSearch {
        MemberSearch {
            wanted: self.wanted.clone(),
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
        self.wanted.send_modify(|wanted| wanted.voice = Some(join));
        VoiceSession {
            wanted: self.wanted.clone(),
            id,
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
    wanted: watch::Sender<Wanted>,
    guild: GuildId,
}

impl MemberSearch {
    /// Members whose nick, username or global name starts with `query`. The
    /// answer is a [`GatewayEvent::MembersChunk`] carrying the returned nonce.
    /// A newer request made before this one went out replaces it.
    pub fn request(&self, query: &str) -> String {
        static COUNTER: AtomicU64 = AtomicU64::new(0);
        let nonce = format!("m{}", COUNTER.fetch_add(1, Ordering::Relaxed));
        let search = Search {
            guild: self.guild,
            query: query.to_owned(),
            nonce: nonce.clone(),
        };
        self.wanted
            .send_modify(|wanted| wanted.search = Some(search));
        nonce
    }
}

pub struct VoiceSession {
    wanted: watch::Sender<Wanted>,
    id: JoinId,
}

impl VoiceSession {
    /// Tells the server whose stream this client watches, so the streamer
    /// sees it among the viewers. `connection_id` is the streamer's.
    pub fn watch(&mut self, connection_id: Option<&str>) {
        self.update(|flags| flags.watching = connection_id.map(str::to_owned));
    }

    /// Shows everyone in the channel that this user muted or deafened itself.
    pub fn mute(&mut self, muted: bool, deafened: bool) {
        self.update(|flags| (flags.self_mute, flags.self_deaf) = (muted, deafened));
    }

    /// Lists our screen share for everyone in the channel, or stops listing it.
    pub fn stream(&mut self, streaming: bool) {
        self.update(|flags| flags.streaming = streaming);
    }

    /// Changes the flags while this is still the current join.
    fn update(&self, change: impl FnOnce(&mut VoiceFlags)) {
        self.wanted
            .send_if_modified(|wanted| match &mut wanted.voice {
                Some(join) if join.id == self.id => {
                    let before = join.flags.clone();
                    change(&mut join.flags);
                    join.flags != before
                }
                _ => false,
            });
    }
}

impl Drop for VoiceSession {
    fn drop(&mut self) {
        self.wanted.send_if_modified(|wanted| {
            let current = wanted.voice.as_ref().is_some_and(|join| join.id == self.id);
            if current {
                wanted.voice = None;
            }
            current
        });
    }
}
