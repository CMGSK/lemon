//! The gateway against a local WebSocket server, on paused tokio time so
//! heartbeats and backoff take no real time and land on exact instants.

use std::future::Future;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;

use futures::channel::mpsc::{UnboundedReceiver, UnboundedSender, unbounded};
use futures::stream::SplitStream;
use futures::{SinkExt as _, StreamExt as _};
use serde_json::{Value, json};
use tokio::io::DuplexStream;
use tokio::time::{Instant, timeout};
use tokio_tungstenite::tungstenite::Message as Frame;
use tokio_tungstenite::tungstenite::protocol::CloseFrame;
use tokio_tungstenite::{WebSocketStream, accept_async};

use fluxer_model::{ChannelChange, ChannelId, GuildId, MessageId, RoleChange, RoleId, UserId};

use super::connection::Endpoint;
use super::{Gateway, GatewayEvent, MessageEvent};

const TOKEN: &str = "local-test-token";
/// Long enough that no heartbeat falls inside a test that is not about them.
const QUIET: u64 = 45_000;
const SECOND: Duration = Duration::from_secs(1);

type Events = tokio::sync::mpsc::Receiver<GatewayEvent>;

/// Fails a test that stops making progress instead of hanging it. Paused
/// time jumps here as soon as every task waits.
async fn bounded<F: Future>(test: F) -> F::Output {
    timeout(Duration::from_secs(3600), test)
        .await
        .expect("the test stalled")
}

struct Server(UnboundedReceiver<DuplexStream>);

impl Server {
    async fn start() -> (Self, Gateway, Events) {
        let (connections, accepted) = unbounded();
        let (gateway, events) = Gateway::start(
            Endpoint::Memory(connections),
            TOKEN.into(),
            &tokio::runtime::Handle::current(),
        );
        (Self(accepted), gateway, events)
    }

    async fn accept(&mut self) -> Peer {
        let stream = self.0.next().await.expect("the gateway stopped");
        Peer::new(accept_async(stream).await.unwrap())
    }

    /// Accepts the next connection and says hello, returning what the
    /// client answered.
    async fn greet(&mut self, heartbeat_interval: u64) -> (Peer, Value) {
        let mut peer = self.accept().await;
        peer.hello(heartbeat_interval);
        let handshake = peer.recv().await;
        (peer, handshake)
    }
}

/// The server's end of one connection. Sends go through a writer task, so a
/// client that stops reading can never block the test.
struct Peer {
    outgoing: UnboundedSender<Frame>,
    /// Frames the client has taken off the wire.
    written: Arc<AtomicU64>,
    incoming: SplitStream<WebSocketStream<DuplexStream>>,
}

impl Peer {
    fn new(socket: WebSocketStream<DuplexStream>) -> Self {
        let (mut sink, incoming) = socket.split();
        let (outgoing, mut frames) = unbounded();
        let written = Arc::new(AtomicU64::new(0));
        let counter = written.clone();
        tokio::spawn(async move {
            while let Some(frame) = frames.next().await {
                if sink.send(frame).await.is_err() {
                    return;
                }
                counter.fetch_add(1, Ordering::Relaxed);
            }
        });
        Self {
            outgoing,
            written,
            incoming,
        }
    }

    fn send(&self, payload: Value) {
        self.outgoing
            .unbounded_send(Frame::Text(payload.to_string().into()))
            .unwrap();
    }

    fn hello(&self, heartbeat_interval: u64) {
        self.send(json!({"op": 10, "d": {"heartbeat_interval": heartbeat_interval}}));
    }

    fn dispatch(&self, seq: u64, kind: &str, d: Value) {
        self.send(json!({"op": 0, "s": seq, "t": kind, "d": d}));
    }

    fn ready(&self, seq: u64, session_id: &str) {
        self.dispatch(seq, "READY", json!({"session_id": session_id}));
    }

    fn close(&self, code: u16) {
        let frame = CloseFrame {
            code: code.into(),
            reason: "".into(),
        };
        self.outgoing
            .unbounded_send(Frame::Close(Some(frame)))
            .unwrap();
    }

    /// The next payload the client sent.
    async fn recv(&mut self) -> Value {
        loop {
            match self.incoming.next().await {
                Some(Ok(Frame::Text(text))) => return serde_json::from_str(&text).unwrap(),
                Some(Ok(_)) => {}
                other => panic!("the client hung up: {other:?}"),
            }
        }
    }

    /// Whether the client sends anything within `period`.
    async fn silent_for(&mut self, period: Duration) -> bool {
        timeout(period, self.recv()).await.is_err()
    }
}

fn message(id: u64) -> Value {
    json!({
        "id": id.to_string(), "channel_id": "2", "type": 0, "content": "hi",
        "timestamp": "2026-01-01T00:00:00Z", "author": {"id": "3", "username": "kit"},
    })
}

async fn next_event(events: &mut Events) -> Option<GatewayEvent> {
    events.recv().await
}

fn created_id(event: Option<GatewayEvent>) -> MessageId {
    match event {
        Some(GatewayEvent::Message(MessageEvent::Created(message))) => message.id,
        _ => panic!("expected a created message"),
    }
}

#[tokio::test(start_paused = true)]
async fn identifies_then_heartbeats_with_the_last_sequence() {
    bounded(async {
        let (mut server, _gateway, _events) = Server::start().await;
        let (mut peer, identify) = server.greet(1_000).await;
        let hello_at = Instant::now();
        assert_eq!(identify["op"], 2);
        assert_eq!(identify["d"]["token"], TOKEN);
        assert_eq!(identify["d"]["properties"]["e2ee_capable"], true);

        peer.ready(5, "s1");
        assert_eq!(peer.recv().await, json!({"op": 1, "d": 5}));
        assert_eq!(hello_at.elapsed(), SECOND);
        peer.send(json!({"op": 11}));
        peer.dispatch(6, "PRESENCE_UPDATE", json!({}));
        assert_eq!(peer.recv().await, json!({"op": 1, "d": 6}));
        assert_eq!(hello_at.elapsed(), 2 * SECOND);
    })
    .await;
}

#[tokio::test(start_paused = true)]
async fn the_server_can_ask_for_a_heartbeat_at_once() {
    bounded(async {
        let (mut server, _gateway, _events) = Server::start().await;
        let (mut peer, _) = server.greet(QUIET).await;
        peer.ready(2, "s1");
        peer.send(json!({"op": 1}));
        assert_eq!(peer.recv().await, json!({"op": 1, "d": 2}));
    })
    .await;
}

#[tokio::test(start_paused = true)]
async fn an_unanswered_heartbeat_reconnects_and_resumes() {
    bounded(async {
        let (mut server, _gateway, _events) = Server::start().await;
        let (mut peer, _) = server.greet(1_000).await;
        let hello_at = Instant::now();
        peer.ready(3, "s1");
        assert_eq!(peer.recv().await["op"], 1);

        // The second beat finds the first unanswered, and a session that
        // started waits the shortest backoff.
        let (_peer, resume) = server.greet(QUIET).await;
        assert_eq!(hello_at.elapsed(), 3 * SECOND);
        assert_eq!(
            resume,
            json!({"op": 6, "d": {"token": TOKEN, "session_id": "s1", "seq": 3}})
        );
    })
    .await;
}

#[tokio::test(start_paused = true)]
async fn a_reconnect_request_resumes() {
    bounded(async {
        let (mut server, _gateway, _events) = Server::start().await;
        let (peer, _) = server.greet(QUIET).await;
        peer.ready(4, "s1");
        peer.send(json!({"op": 7}));
        let (_peer, resume) = server.greet(QUIET).await;
        assert_eq!(resume["op"], 6);
        assert_eq!(resume["d"]["seq"], 4);
    })
    .await;
}

#[tokio::test(start_paused = true)]
async fn reconnects_back_off_exponentially_until_a_session_starts() {
    bounded(async {
        let (mut server, _gateway, _events) = Server::start().await;
        let mut peer = server.accept().await;
        let mut gaps = Vec::new();
        for _ in 0..6 {
            peer.close(1000);
            let closed_at = Instant::now();
            peer = server.accept().await;
            gaps.push(closed_at.elapsed().as_secs());
        }
        assert_eq!(gaps, [1, 2, 4, 8, 16, 30]);

        peer.hello(QUIET);
        peer.recv().await;
        peer.ready(1, "s1");
        peer.close(1000);
        let closed_at = Instant::now();
        server.accept().await;
        assert_eq!(closed_at.elapsed(), SECOND);
    })
    .await;
}

#[tokio::test(start_paused = true)]
async fn a_server_that_never_says_hello_is_tried_again() {
    bounded(async {
        let (mut server, _gateway, _events) = Server::start().await;
        // One connection never becomes a WebSocket, the next stays silent.
        let _unanswered = server.0.next().await.expect("the gateway stopped");
        let _silent = server.accept().await;
        let (_peer, identify) = server.greet(QUIET).await;
        assert_eq!(identify["op"], 2);
    })
    .await;
}

#[tokio::test(start_paused = true)]
async fn a_fatal_close_stops_the_gateway() {
    bounded(async {
        let (mut server, _gateway, mut events) = Server::start().await;
        let (peer, _) = server.greet(QUIET).await;
        peer.close(4004);
        assert!(next_event(&mut events).await.is_none());
        // No connection attempt follows.
        assert!(server.0.next().await.is_none());
    })
    .await;
}

#[tokio::test(start_paused = true)]
async fn other_closes_resume_and_session_closes_identify_anew() {
    bounded(async {
        let (mut server, _gateway, _events) = Server::start().await;
        let (peer, _) = server.greet(QUIET).await;
        peer.ready(1, "s1");
        peer.close(1001);

        let (peer, resume) = server.greet(QUIET).await;
        assert_eq!(resume["op"], 6);
        peer.dispatch(2, "RESUMED", json!({}));
        peer.close(4009);

        let (_peer, identify) = server.greet(QUIET).await;
        assert_eq!(identify["op"], 2);
    })
    .await;
}

#[tokio::test(start_paused = true)]
async fn an_invalid_session_identifies_again_on_the_same_connection() {
    bounded(async {
        let (mut server, _gateway, _events) = Server::start().await;
        let (mut peer, _) = server.greet(QUIET).await;
        peer.ready(1, "s1");
        peer.send(json!({"op": 9, "d": false}));
        assert_eq!(peer.recv().await["op"], 2);
    })
    .await;
}

#[tokio::test(start_paused = true)]
async fn malformed_events_are_skipped() {
    bounded(async {
        let (mut server, _gateway, mut events) = Server::start().await;
        let (peer, _) = server.greet(QUIET).await;
        peer.dispatch(1, "MESSAGE_CREATE", json!({"id": "not a snowflake"}));
        peer.dispatch(2, "MESSAGE_CREATE", message(7));
        assert_eq!(created_id(next_event(&mut events).await), MessageId::new(7));
    })
    .await;
}

#[tokio::test(start_paused = true)]
async fn channel_events_say_whose_channels_changed() {
    let guild = GuildId::new(5);
    bounded(async {
        let (mut server, _gateway, mut events) = Server::start().await;
        let (peer, _) = server.greet(QUIET).await;
        for (seq, name) in [(1, "CHANNEL_CREATE"), (2, "CHANNEL_UPDATE")] {
            let channel = json!({"id": "7", "type": 0, "name": "general", "guild_id": "5"});
            peer.dispatch(seq, name, channel);
            let Some(GatewayEvent::GuildChannels(whose, ChannelChange::Upserted(channels))) =
                next_event(&mut events).await
            else {
                panic!("{name} changes the guild's channels");
            };
            assert_eq!(whose, guild);
            assert_eq!(channels[0].id, ChannelId::new(7));
        }

        let reordered = json!({"guild_id": "5", "channels": [
            {"id": "7", "type": 0, "position": 1},
            {"id": "malformed"},
            {"id": "8", "type": 0, "position": 0},
        ]});
        peer.dispatch(3, "CHANNEL_UPDATE_BULK", reordered);
        let Some(GatewayEvent::GuildChannels(whose, ChannelChange::Upserted(channels))) =
            next_event(&mut events).await
        else {
            panic!("a reorder changes several at once");
        };
        assert_eq!(whose, guild);
        let ids: Vec<_> = channels.iter().map(|channel| channel.id).collect();
        assert_eq!(ids, [ChannelId::new(7), ChannelId::new(8)]);

        let deleted = json!({"id": "7", "type": 0, "guild_id": "5"});
        peer.dispatch(4, "CHANNEL_DELETE", deleted);
        assert!(matches!(
            next_event(&mut events).await,
            Some(GatewayEvent::GuildChannels(whose, ChannelChange::Removed(id)))
                if whose == guild && id == ChannelId::new(7)
        ));

        peer.dispatch(5, "CHANNEL_CREATE", json!({"id": "9", "type": 1}));
        assert!(matches!(
            next_event(&mut events).await,
            Some(GatewayEvent::PrivateChannelChanged(channel)) if channel.id == ChannelId::new(9)
        ));
        peer.dispatch(6, "CHANNEL_DELETE", json!({"id": "9", "type": 1}));
        assert!(matches!(
            next_event(&mut events).await,
            Some(GatewayEvent::PrivateChannelRemoved(id)) if id == ChannelId::new(9)
        ));
    })
    .await;
}

#[tokio::test(start_paused = true)]
async fn an_outage_does_not_remove_a_guild() {
    bounded(async {
        let (mut server, _gateway, mut events) = Server::start().await;
        let (peer, _) = server.greet(QUIET).await;
        peer.dispatch(1, "GUILD_DELETE", json!({"id": "5", "unavailable": true}));
        peer.dispatch(2, "GUILD_DELETE", json!({"id": "6"}));
        assert!(matches!(
            next_event(&mut events).await,
            Some(GatewayEvent::GuildRemoved(guild)) if guild == GuildId::new(6)
        ));
    })
    .await;
}

#[tokio::test(start_paused = true)]
async fn role_and_member_events_say_what_changed() {
    let guild = GuildId::new(5);
    let role = |id: &str| json!({"id": id, "name": "mods", "color": 0, "position": 1});
    bounded(async {
        let (mut server, _gateway, mut events) = Server::start().await;
        let (peer, _) = server.greet(QUIET).await;
        let changed = [
            (
                "GUILD_ROLE_CREATE",
                json!({"guild_id": "5", "role": role("7")}),
            ),
            (
                "GUILD_ROLE_UPDATE",
                json!({"guild_id": "5", "role": role("7")}),
            ),
            (
                "GUILD_ROLE_UPDATE_BULK",
                json!({"guild_id": "5", "roles": [{"id": "malformed"}, role("7")]}),
            ),
        ];
        for (seq, (name, payload)) in (1..).zip(changed) {
            peer.dispatch(seq, name, payload);
            let Some(GatewayEvent::GuildRoles(whose, RoleChange::Upserted(roles))) =
                next_event(&mut events).await
            else {
                panic!("{name} changes the guild's roles");
            };
            assert_eq!(whose, guild);
            let ids: Vec<_> = roles.iter().map(|role| role.id).collect();
            assert_eq!(ids, [RoleId::new(7)]);
        }
        peer.dispatch(
            4,
            "GUILD_ROLE_DELETE",
            json!({"guild_id": "5", "role_id": "7"}),
        );
        assert!(matches!(
            next_event(&mut events).await,
            Some(GatewayEvent::GuildRoles(whose, RoleChange::Removed(role)))
                if whose == guild && role == RoleId::new(7)
        ));

        let member = json!({
            "guild_id": "5", "user": {"id": "3", "username": "ada"}, "nick": null, "roles": ["7"],
        });
        peer.dispatch(5, "GUILD_MEMBER_UPDATE", member);
        let Some(GatewayEvent::GuildMember(whose, member)) = next_event(&mut events).await else {
            panic!("a member changed");
        };
        assert_eq!((whose, member.user.id), (guild, UserId::new(3)));
        assert_eq!(member.roles, [RoleId::new(7)]);
    })
    .await;
}

#[tokio::test(start_paused = true)]
async fn a_bulk_delete_deletes_each_message() {
    bounded(async {
        let (mut server, _gateway, mut events) = Server::start().await;
        let (peer, _) = server.greet(QUIET).await;
        peer.dispatch(
            1,
            "MESSAGE_DELETE_BULK",
            json!({"ids": ["1", "2"], "channel_id": "9"}),
        );
        for expected in [MessageId::new(1), MessageId::new(2)] {
            assert!(matches!(
                next_event(&mut events).await,
                Some(GatewayEvent::Message(MessageEvent::Deleted { id, channel_id }))
                    if id == expected && channel_id == ChannelId::new(9)
            ));
        }
    })
    .await;
}

#[tokio::test(start_paused = true)]
async fn a_ready_snapshot_reaches_the_app_and_its_session_resumes() {
    let ready: Value = serde_json::from_str(include_str!("../../tests/fixtures/ready.json"))
        .expect("the fixture is JSON");
    bounded(async {
        let (mut server, _gateway, mut events) = Server::start().await;
        let (peer, _) = server.greet(QUIET).await;
        peer.dispatch(1, "READY", ready);

        let Some(GatewayEvent::UserTraits(user)) = next_event(&mut events).await else {
            panic!("READY starts with the account");
        };
        assert_eq!(user.id, UserId::new(1_453_800_000_000_000_007));
        // READY is the whole account, so missing traits mean none.
        assert_eq!(user.traits, Some(Vec::new()));

        let Some(GatewayEvent::GuildVoiceStates(grove)) = next_event(&mut events).await else {
            panic!("then each guild");
        };
        assert_eq!(grove.id, GuildId::new(1_453_600_000_000_000_001));
        let owner = grove
            .properties
            .as_ref()
            .and_then(|properties| properties.owner_id);
        assert_eq!(owner, Some(user.id));
        let members: Vec<_> = grove.members.iter().map(|member| member.user.id).collect();
        assert_eq!(
            members,
            [
                UserId::new(1_453_800_000_000_000_007),
                UserId::new(1_453_800_000_000_000_008)
            ],
            "the malformed member is skipped, not the guild"
        );
        assert_eq!(grove.presences[0].status.as_deref(), Some("dnd"));
        assert_eq!(grove.voice_states[0].connection_id.as_deref(), Some("c-8"));
        assert_eq!(grove.roles.len(), 2);
        assert_eq!(grove.emojis.as_ref().map(Vec::len), Some(1));

        let Some(GatewayEvent::GuildVoiceStates(unavailable)) = next_event(&mut events).await
        else {
            panic!("an unavailable guild still arrives");
        };
        assert_eq!(unavailable.id, GuildId::new(1_453_600_000_000_000_002));
        assert!(unavailable.members.is_empty());

        let Some(GatewayEvent::SocialReady(social)) = next_event(&mut events).await else {
            panic!("then friends and direct messages");
        };
        assert_eq!(social.relationships.map(|all| all.len()), Some(2));
        assert_eq!(social.users[0].id, UserId::new(1_453_800_000_000_000_009));
        assert_eq!(social.presences[0].status.as_deref(), Some("idle"));
        let channels = social
            .private_channels
            .expect("READY lists direct messages");
        assert_eq!(
            channels[0].last_message_id,
            Some(MessageId::new(1_453_912_345_678_901_250))
        );

        assert!(matches!(
            next_event(&mut events).await,
            Some(GatewayEvent::SessionStarted)
        ));

        peer.close(1001);
        let (peer, resume) = server.greet(QUIET).await;
        assert_eq!(resume["op"], 6);
        assert_eq!(resume["d"]["session_id"], "s-ready-1");
        assert_eq!(resume["d"]["seq"], 1);

        // A resumed session replays what was missed, so it is not a new one.
        peer.dispatch(2, "RESUMED", json!({}));
        peer.dispatch(3, "MESSAGE_CREATE", message(7));
        assert_eq!(created_id(next_event(&mut events).await), MessageId::new(7));
    })
    .await;
}

#[tokio::test(start_paused = true)]
async fn commands_wait_until_the_session_starts() {
    bounded(async {
        let (mut server, gateway, _events) = Server::start().await;
        gateway.focus_guild(GuildId::new(7));
        let (mut peer, _) = server.greet(QUIET).await;
        assert!(peer.silent_for(10 * SECOND).await);
        peer.ready(1, "s1");
        assert_eq!(
            peer.recv().await,
            json!({"op": 14, "d": {"subscriptions": {"7": {"active": true}}}})
        );
    })
    .await;
}

#[tokio::test(start_paused = true)]
async fn a_stalled_consumer_stays_connected_and_loses_nothing() {
    const MESSAGES: u64 = 2_000;
    bounded(async {
        let (mut server, _gateway, mut events) = Server::start().await;
        let (mut peer, _) = server.greet(1_000).await;
        for id in 1..=MESSAGES {
            peer.dispatch(id, "MESSAGE_CREATE", message(id));
        }
        // Nobody reads events for half a minute of heartbeats.
        for _ in 0..30 {
            assert_eq!(peer.recv().await["op"], 1);
            peer.send(json!({"op": 11}));
        }
        // The gateway stopped reading, which holds the server back instead
        // of queueing every event in memory.
        assert!(peer.written.load(Ordering::Relaxed) < MESSAGES);
        for id in 1..=MESSAGES {
            assert_eq!(
                created_id(next_event(&mut events).await),
                MessageId::new(id)
            );
        }
    })
    .await;
}

#[tokio::test(start_paused = true)]
async fn commands_made_while_waiting_collapse_into_the_latest() {
    bounded(async {
        let (mut server, gateway, _events) = Server::start().await;
        for guild in 1..=3 {
            gateway.focus_guild(GuildId::new(guild));
        }
        let first = gateway.join_voice(GuildId::new(3), ChannelId::new(10));
        let mut second = gateway.join_voice(GuildId::new(3), ChannelId::new(11));
        drop(first);
        second.mute(true, false);
        second.mute(true, true);
        let search = gateway.member_search(GuildId::new(3));
        search.request("a");
        let nonce = search.request("am");

        let (mut peer, _) = server.greet(QUIET).await;
        peer.ready(1, "s1");
        assert_eq!(
            peer.recv().await,
            json!({"op": 14, "d": {"subscriptions": {"3": {"active": true}}}})
        );
        let join = peer.recv().await;
        assert_eq!(join["d"]["channel_id"], "11");
        // The flags wait for the voice server, as they always have.
        assert_eq!(join["d"]["self_mute"], false);
        let request = peer.recv().await;
        assert_eq!(request["op"], 8);
        assert_eq!(request["d"]["query"], "am");
        assert_eq!(request["d"]["nonce"], nonce.as_str());
        assert!(peer.silent_for(10 * SECOND).await);

        peer.dispatch(
            2,
            "VOICE_SERVER_UPDATE",
            json!({"token": "t", "endpoint": "e", "connection_id": "c1", "channel_id": "11"}),
        );
        let flags = peer.recv().await;
        assert_eq!(flags["d"]["connection_id"], "c1");
        assert_eq!(
            (&flags["d"]["self_mute"], &flags["d"]["self_deaf"]),
            (&json!(true), &json!(true))
        );
    })
    .await;
}
