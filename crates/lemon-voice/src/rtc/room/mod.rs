//! LiveKit Room built on `str0m`, `livekit-protocol`, and direct WebSocket
//! signaling (`signal.rs`).
//!
//! Manages dual PeerConnections (publisher + subscriber), remote participant/publication
//! snapshots, optional LiveKit E2EE (`FrameCryptor`), and automatic reconnect/rejoin.

use std::collections::{HashMap, HashSet};
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant};

use anyhow::{Context, Result, anyhow};
use livekit_protocol as proto;
use serde::{Deserialize, Serialize};
use str0m::format::Codec;
use str0m::media::{Direction, MediaData, MediaKind, MediaTime, Mid};
use str0m::stats::{MediaIngressStats, PeerStats};
use tokio::sync::{Mutex, RwLock, mpsc, oneshot};
use tokio_util::sync::{CancellationToken, DropGuard};

use super::e2ee::FrameCryptor;
use super::peer::{AddedMediaInfo, EncodedFrame, PeerEvent, PeerRole, RtcPeer};
pub use super::publications::PublishedTrack;
use super::publications::{self, Publications, Route, TrackRequest};
use super::sdp::prioritize_video_codec_in_sdp;
use super::session::{Session, leave_action};
use super::signal::{SignalClient, SignalEvent, SignalEvents, Terminated};
mod driver;
mod negotiation;
mod publisher;
mod reconnect;
use super::stun;
use crate::types::{ParticipantIdentity, TrackKind, TrackSid, TrackSource};
use lemon_video::VideoResolution;
pub(crate) use negotiation::TrackPublishTimeout;
use publisher::PublicationManager;

#[derive(Debug, Clone)]
pub struct RemotePublication {
    pub participant_sid: String,
    pub participant_identity: ParticipantIdentity,
    pub sid: TrackSid,
    pub kind: TrackKind,
    pub source: TrackSource,
}

#[derive(Debug, Clone)]
pub struct RemoteParticipant {
    pub identity: ParticipantIdentity,
    pub publications: HashMap<TrackSid, RemotePublication>,
}

#[derive(Debug)]
pub enum RoomEvent {
    Connected {
        participants: Vec<RemoteParticipant>,
    },
    TrackPublished {
        participant: RemoteParticipant,
        publication: RemotePublication,
    },
    TrackUnpublished {
        participant: RemoteParticipant,
        publication: RemotePublication,
    },
    ParticipantDisconnected(ParticipantIdentity),
    TrackSubscribed {
        mid: Mid,
        publication: RemotePublication,
    },
    TrackUnsubscribed {
        publication: RemotePublication,
    },
    MediaData {
        track_sid: TrackSid,
        data: Box<MediaData>,
        lease: super::peer::MediaLease,
    },
    KeyframeRequested(PublishedTrack),
    SubscriberIngressStats {
        track_sid: TrackSid,
        stats: MediaIngressStats,
    },
    SubscriberPeerStats(PeerStats, bool),
    Reconnecting,
    Reconnected,
    Disconnected(String),
}

#[derive(Serialize, Deserialize)]
struct TrickleCandidateInit {
    candidate: String,
    #[serde(rename = "sdpMid")]
    sdp_mid: Option<String>,
    #[serde(rename = "sdpMLineIndex")]
    sdp_mline_index: Option<u32>,
}

struct RoomState {
    signal: Arc<SignalClient>,
    publisher: RtcPeer,
    subscriber: RtcPeer,
}

struct RoomShared {
    url: String,
    session: std::sync::Mutex<Session>,
    /// Ours, which LiveKit also lists in participant updates.
    local_identity: String,
    auto_subscribe: bool,
    e2ee: Option<Arc<FrameCryptor>>,
    state: Arc<RwLock<RoomState>>,
    participants: RwLock<HashMap<ParticipantIdentity, RemoteParticipant>>,
    publisher: Arc<PublicationManager>,
}

/// A live connection to a LiveKit room built on `str0m` and direct signaling.
#[derive(Clone)]
pub struct LiveKitRoom {
    shared: Arc<RoomShared>,
    driver_cancel: CancellationToken,
    /// Stops the driver when the last handle goes, so a room dropped without
    /// `close` still leaves.
    _driver: Arc<DropGuard>,
}

impl LiveKitRoom {
    pub async fn connect(
        url: &str,
        token: &str,
        auto_subscribe: bool,
        e2ee_key: Option<&str>,
    ) -> Result<(Self, mpsc::UnboundedReceiver<RoomEvent>)> {
        // Run 100k-iteration PBKDF2-HMAC-SHA256 on a blocking worker
        // concurrently with the TLS/WebSocket signaling handshake.
        let e2ee_fut = async {
            match e2ee_key {
                Some(key) => {
                    let bytes = key.as_bytes().to_vec();
                    let cryptor = tokio::task::spawn_blocking(move || {
                        FrameCryptor::from_shared_key(&bytes).map(Arc::new)
                    })
                    .await
                    .context("E2EE key derivation task failed")??;
                    Ok::<_, anyhow::Error>(Some(cryptor))
                }
                None => Ok(None),
            }
        };
        let (e2ee, (signal, join_response, signal_events)) =
            tokio::try_join!(e2ee_fut, connect_signal(url, token, auto_subscribe))?;

        let (publisher, pub_events, subscriber, sub_events) =
            spawn_peers(url, &join_response).await?;

        let mut participants_map = HashMap::new();
        for p in &join_response.other_participants {
            let rp = participant_from_proto(p);
            participants_map.insert(rp.identity.clone(), rp);
        }
        let initial_participants: Vec<RemoteParticipant> =
            participants_map.values().cloned().collect();
        let state = Arc::new(RwLock::new(RoomState {
            signal,
            publisher,
            subscriber,
        }));
        let publisher = Arc::new(PublicationManager::new(state.clone(), e2ee.clone()));

        let shared = Arc::new(RoomShared {
            url: url.to_owned(),
            session: std::sync::Mutex::new(Session::joined(&join_response, token.to_owned())),
            local_identity: join_response
                .participant
                .as_ref()
                .map(|p| p.identity.clone())
                .unwrap_or_default(),
            auto_subscribe,
            e2ee,
            state,
            publisher,
            participants: RwLock::new(participants_map),
        });

        let (event_tx, event_rx) = mpsc::unbounded_channel();
        let _ = event_tx.send(RoomEvent::Connected {
            participants: initial_participants,
        });

        let driver_cancel = CancellationToken::new();
        tokio::spawn(driver::run(
            shared.clone(),
            signal_events,
            pub_events,
            sub_events,
            event_tx,
            driver_cancel.clone(),
        ));

        Ok((
            Self {
                shared,
                _driver: Arc::new(driver_cancel.clone().drop_guard()),
                driver_cancel,
            },
            event_rx,
        ))
    }

    pub async fn remote_participant(
        &self,
        identity: &ParticipantIdentity,
    ) -> Option<RemoteParticipant> {
        self.shared.participants.read().await.get(identity).cloned()
    }

    pub async fn remote_participants(&self) -> HashMap<ParticipantIdentity, RemoteParticipant> {
        self.shared.participants.read().await.clone()
    }

    pub async fn publish_video_track(
        &self,
        name: &str,
        source: TrackSource,
        codec: Codec,
        size: VideoResolution,
        max_bitrate: u32,
        stream: &str,
    ) -> Result<PublishedTrack> {
        self.shared
            .publisher
            .publish(
                TrackRequest::Video {
                    name: name.to_owned(),
                    source,
                    codec,
                    width: size.width,
                    height: size.height,
                    max_bitrate,
                    stream: stream.to_owned(),
                },
                false,
            )
            .await
    }

    pub async fn publish_audio_track(
        &self,
        name: &str,
        source: TrackSource,
        red: bool,
        stream: &str,
        muted: bool,
    ) -> Result<PublishedTrack> {
        self.shared
            .publisher
            .publish(
                TrackRequest::Audio {
                    name: name.to_owned(),
                    source,
                    red,
                    stream: stream.to_owned(),
                },
                muted,
            )
            .await
    }

    pub async fn unpublish_track(&self, track: PublishedTrack) -> Result<()> {
        self.shared.publisher.unpublish_track(track).await
    }
    pub async fn set_track_muted(&self, track: PublishedTrack, muted: bool) {
        self.shared.publisher.set_track_muted(track, muted).await
    }
    pub async fn set_subscribed(
        &self,
        participant_sid: &str,
        track_sid: &TrackSid,
        subscribe: bool,
    ) {
        let signal = {
            let state = self.shared.state.read().await;
            let mut session = self.shared.session.lock().unwrap();
            let sid = track_sid.as_str();
            if subscribe != self.shared.auto_subscribe {
                session.exceptions.insert(sid.to_owned());
            } else {
                session.exceptions.remove(sid);
            }
            if !subscribe {
                session.disabled.remove(sid);
            }
            state.signal.clone()
        };
        let sid_owned = track_sid.as_str().to_owned();
        let req = proto::UpdateSubscription {
            track_sids: vec![sid_owned.clone()],
            subscribe,
            participant_tracks: vec![proto::ParticipantTracks {
                participant_sid: participant_sid.to_owned(),
                track_sids: vec![sid_owned],
            }],
        };
        let _ = signal
            .send(proto::signal_request::Message::Subscription(req))
            .await;
    }

    pub async fn set_track_enabled(&self, track_sid: &TrackSid, enabled: bool) {
        let signal = {
            let state = self.shared.state.read().await;
            let mut session = self.shared.session.lock().unwrap();
            let sid = track_sid.as_str();
            if enabled {
                session.disabled.remove(sid);
            } else {
                session.disabled.insert(sid.to_owned());
            }
            state.signal.clone()
        };
        let req = proto::UpdateTrackSettings {
            track_sids: vec![track_sid.as_str().to_owned()],
            disabled: !enabled,
            quality: proto::VideoQuality::High as i32,
            ..Default::default()
        };
        let _ = signal
            .send(proto::signal_request::Message::TrackSetting(req))
            .await;
    }

    pub fn video_ready(&self, track: PublishedTrack) -> bool {
        self.shared.publisher.video_ready(track)
    }
    pub fn video_needs_sync(&self) -> bool {
        self.shared.publisher.video_needs_sync()
    }
    pub fn write_frame(
        &self,
        track: &PublishedTrack,
        rtp_time: MediaTime,
        data: Arc<[u8]>,
        permission: crate::lifecycle::Transmission,
    ) {
        self.shared
            .publisher
            .write_frame(track, rtp_time, data, permission);
    }

    /// Decrypts a received E2EE video frame on the caller's worker thread so
    /// large keyframe bursts never stall audio/signaling in `room::driver`.
    /// Returns `Ok(None)` when E2EE is disabled, `Ok(Some(plain))` on success,
    /// or `Err(())` when decryption failed.
    pub fn decrypt_video(&self, codec: Codec, data: &[u8]) -> Result<Option<bytes::Bytes>, ()> {
        match &self.shared.e2ee {
            Some(cryptor) => cryptor
                .decrypt(codec, data)
                .map(|plain| Some(bytes::Bytes::from(plain)))
                .ok_or(()),
            None => Ok(None),
        }
    }
    pub fn request_keyframe(&self, mid: Mid) {
        if let Ok(st) = self.shared.state.try_read() {
            st.subscriber.request_keyframe(mid);
        }
    }

    /// The bandwidth str0m estimates the publisher can send, once known.
    pub fn egress_estimate(&self) -> Option<u64> {
        self.shared.publisher.egress_estimate()
    }
    pub fn set_publisher_bwe(&self, minimum: u64, desired: u64) {
        self.shared.publisher.set_publisher_bwe(minimum, desired);
    }
    pub async fn close(&self) {
        self.driver_cancel.cancel();
        self.shared.publisher.negotiation.cancel();
        let st = self.shared.state.read().await;
        st.publisher.shutdown();
        st.subscriber.shutdown();
        st.signal.close().await;
    }
}

impl RoomShared {
    async fn resume(&self) -> Result<SignalEvents> {
        let _guard = self.publisher.try_idle()?;
        let (sid, token) = {
            let session = self.session.lock().unwrap();
            (session.sid.clone(), session.token.clone())
        };
        anyhow::ensure!(!sid.is_empty(), "no session to resume");
        let (client, events) =
            SignalClient::resume(&self.url, &token, self.auto_subscribe, &sid).await?;
        // Each subscription edit holds the read guard until it records intent
        // and selects its socket. Include all pre-swap edits in the first
        // message, then let later edits use the replacement socket.
        let mut st = self.state.write().await;
        let sync = self
            .session
            .lock()
            .unwrap()
            .sync(self.auto_subscribe, self.publisher.snapshot());
        client
            .send(proto::signal_request::Message::SyncState(sync))
            .await?;
        st.signal.abort();
        st.signal = client;
        Ok(events)
    }
}

async fn connect_signal(
    url: &str,
    token: &str,
    auto_subscribe: bool,
) -> Result<(Arc<SignalClient>, proto::JoinResponse, SignalEvents)> {
    SignalClient::connect(url, token, auto_subscribe)
        .await
        .context("LiveKit signal connect failed")
}

async fn spawn_peers(
    url: &str,
    join_response: &proto::JoinResponse,
) -> Result<(
    RtcPeer,
    mpsc::UnboundedReceiver<PeerEvent>,
    RtcPeer,
    mpsc::UnboundedReceiver<PeerEvent>,
)> {
    let bind_ip = stun::local_bind_ip(url).await?;
    let servers = &join_response.ice_servers;
    let ((publisher, pub_events), (subscriber, sub_events)) = tokio::try_join!(
        RtcPeer::spawn(PeerRole::Publisher, bind_ip, servers, Some(4_000_000)),
        RtcPeer::spawn(PeerRole::Subscriber, bind_ip, servers, None),
    )?;
    Ok((publisher, pub_events, subscriber, sub_events))
}

async fn send_trickles(signal: &SignalClient, candidates: &[String], target: proto::SignalTarget) {
    for cand in candidates {
        let init = TrickleCandidateInit {
            candidate: cand.clone(),
            sdp_mid: Some("0".to_owned()),
            sdp_mline_index: Some(0),
        };
        if let Ok(candidate_init) = serde_json::to_string(&init) {
            let _ = signal
                .send(proto::signal_request::Message::Trickle(
                    proto::TrickleRequest {
                        candidate_init,
                        target: target as i32,
                        r#final: false,
                    },
                ))
                .await;
        }
    }
}

fn participant_from_proto(p: &proto::ParticipantInfo) -> RemoteParticipant {
    let identity = ParticipantIdentity::from(p.identity.as_str());
    let mut publications = HashMap::new();
    for track in &p.tracks {
        let sid = TrackSid::from(track.sid.as_str());
        let pub_info = RemotePublication {
            participant_sid: p.sid.clone(),
            participant_identity: identity.clone(),
            sid: sid.clone(),
            kind: TrackKind::from(
                proto::TrackType::try_from(track.r#type).unwrap_or(proto::TrackType::Audio),
            ),
            source: TrackSource::from(
                proto::TrackSource::try_from(track.source).unwrap_or(proto::TrackSource::Unknown),
            ),
        };
        publications.insert(sid, pub_info);
    }
    RemoteParticipant {
        identity,
        publications,
    }
}

#[cfg(test)]
mod tests;
#[cfg(test)]
pub(crate) use tests::loopback_room;

#[cfg(test)]
pub(crate) fn test_track() -> PublishedTrack {
    Publications::default().reserve()
}
