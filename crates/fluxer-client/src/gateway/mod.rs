use std::sync::atomic::{AtomicU64, Ordering};

use tokio::sync::{mpsc, watch};
use tokio::task::JoinHandle;

use fluxer_model::{ChannelId, GuildId, MemberRange};

use crate::Session;
use connection::{Connection, Endpoint};
use wanted::{Search, Wanted};

#[cfg(test)]
mod bench;
mod connection;
mod inbound;
mod outbound;
#[cfg(test)]
mod tests;
mod wanted;

pub use inbound::{GatewayEvent, GuildVoiceStates, MessageEvent, VoiceServer};

const EVENT_BUFFER: usize = 256;

pub struct Gateway {
    wanted: watch::Sender<Wanted>,
    joins: AtomicU64,
    task: JoinHandle<()>,
}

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
    watching: Option<String>,
    self_mute: bool,
    self_deaf: bool,
    streaming: bool,
}

impl Gateway {
    pub fn connect(
        session: &Session,
        runtime: &tokio::runtime::Handle,
    ) -> (Self, mpsc::Receiver<GatewayEvent>) {
        Self::start(
            Endpoint::Url(session.gateway_url().into()),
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

    pub fn focus_guild(&self, guild: GuildId) {
        self.wanted.send_modify(|wanted| {
            wanted.focus = Some(guild);
            wanted.members = None;
        });
    }

    pub fn subscribe_members(&self, members: Option<(ChannelId, Vec<MemberRange>)>) {
        self.wanted.send_modify(|wanted| {
            wanted.members = members;
            // A retry can request the same ranges.
            wanted.members_asked = wanted.members_asked.wrapping_add(1);
        });
    }

    pub fn member_search(&self, guild: GuildId) -> MemberSearch {
        MemberSearch {
            wanted: self.wanted.clone(),
            guild,
        }
    }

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

#[derive(Clone)]
pub struct MemberSearch {
    wanted: watch::Sender<Wanted>,
    guild: GuildId,
}

impl MemberSearch {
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
    pub fn watch(&mut self, connection_id: Option<&str>) {
        self.update(|flags| flags.watching = connection_id.map(str::to_owned));
    }

    pub fn mute(&mut self, muted: bool, deafened: bool) {
        self.update(|flags| (flags.self_mute, flags.self_deaf) = (muted, deafened));
    }

    pub fn stream(&mut self, streaming: bool) {
        self.update(|flags| flags.streaming = streaming);
    }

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
