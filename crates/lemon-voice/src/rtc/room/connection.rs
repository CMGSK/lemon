use std::collections::HashMap;

use anyhow::{Context as _, Result};
use livekit_protocol as proto;
use tokio::sync::mpsc;

use super::{RemoteParticipant, RoomState, participant_from_proto};
use crate::rtc::peer::{PeerEvent, PeerRole, RtcPeer};
use crate::rtc::signal::{SignalClient, SignalEvents};
use crate::rtc::stun;
use crate::types::ParticipantIdentity;

const PUBLISHER_BITRATE: u64 = 4_000_000;

pub(super) struct Connection {
    pub state: RoomState,
    pub join: proto::JoinResponse,
    pub events: ConnectionEvents,
}

pub(super) struct ConnectionEvents {
    pub signal: SignalEvents,
    pub publisher: mpsc::UnboundedReceiver<PeerEvent>,
    pub subscriber: mpsc::UnboundedReceiver<PeerEvent>,
}

impl Connection {
    pub(super) async fn open(url: &str, token: &str, auto_subscribe: bool) -> Result<Self> {
        let (signal, join, signal_events) = SignalClient::connect(url, token, auto_subscribe)
            .await
            .context("LiveKit signal connect failed")?;
        let bind_ip = stun::local_bind_ip(url).await?;
        let servers = &join.ice_servers;
        let ((publisher, publisher_events), (subscriber, subscriber_events)) = tokio::try_join!(
            RtcPeer::spawn(
                PeerRole::Publisher,
                bind_ip,
                servers,
                Some(PUBLISHER_BITRATE)
            ),
            RtcPeer::spawn(PeerRole::Subscriber, bind_ip, servers, None),
        )?;
        Ok(Self {
            state: RoomState {
                signal,
                publisher,
                subscriber,
            },
            join,
            events: ConnectionEvents {
                signal: signal_events,
                publisher: publisher_events,
                subscriber: subscriber_events,
            },
        })
    }

    pub(super) fn participants(&self) -> HashMap<ParticipantIdentity, RemoteParticipant> {
        self.join
            .other_participants
            .iter()
            .map(participant_from_proto)
            .map(|participant| (participant.identity.clone(), participant))
            .collect()
    }
}
