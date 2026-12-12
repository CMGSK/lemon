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

use super::e2ee::FrameCryptor;
use super::peer::{AddedMediaInfo, EncodedFrame, PeerEvent, PeerRole, RtcPeer};
pub use super::publications::PublishedTrack;
use super::publications::{self, Publications, Route, TrackRequest};
use super::sdp::prioritize_video_codec_in_sdp;
use super::session::{Session, leave_action};
use super::signal::{SignalClient, SignalEvent, SignalEvents, Terminated};
mod driver;
use super::stun;
use crate::voice::types::{ParticipantIdentity, TrackKind, TrackSid, TrackSource, VideoResolution};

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
    state: RwLock<RoomState>,
    participants: RwLock<HashMap<ParticipantIdentity, RemoteParticipant>>,
    /// Serializes publisher SDP offer/answer exchanges so two publishes never collide.
    publish_lock: Arc<Mutex<()>>,
    pending_tracks: Mutex<HashMap<String, oneshot::Sender<proto::TrackInfo>>>,
    pending_answer: Mutex<Option<oneshot::Sender<String>>>,
    publications: std::sync::Mutex<Publications>,
    /// The last `(minimum, desired)` asked of the publisher's BWE, which a
    /// rejoin's new publisher needs too.
    publisher_bwe: std::sync::Mutex<Option<(u64, u64)>>,
    /// What the publisher peer may send, in bits per second. Zero until the
    /// first estimate.
    egress_estimate: AtomicU64,
}

/// A live connection to a LiveKit room built on `str0m` and direct signaling.
#[derive(Clone)]
pub struct LiveKitRoom {
    shared: Arc<RoomShared>,
    driver_cancel: Arc<tokio::sync::Notify>,
}

impl LiveKitRoom {
    pub async fn connect(
        url: &str,
        token: &str,
        auto_subscribe: bool,
        e2ee_key: Option<&str>,
    ) -> Result<(Self, mpsc::UnboundedReceiver<RoomEvent>)> {
        let e2ee = e2ee_key
            .map(|k| FrameCryptor::from_shared_key(k.as_bytes()).map(Arc::new))
            .transpose()?;
        let (signal, join_response, signal_events) =
            connect_signal(url, token, auto_subscribe).await?;

        let (publisher, pub_events, subscriber, sub_events) =
            spawn_peers(url, &join_response).await?;

        let mut participants_map = HashMap::new();
        for p in &join_response.other_participants {
            let rp = participant_from_proto(p);
            participants_map.insert(rp.identity.clone(), rp);
        }
        let initial_participants: Vec<RemoteParticipant> =
            participants_map.values().cloned().collect();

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
            state: RwLock::new(RoomState {
                signal,
                publisher,
                subscriber,
            }),
            participants: RwLock::new(participants_map),
            publish_lock: Arc::new(Mutex::new(())),
            pending_tracks: Mutex::new(HashMap::new()),
            pending_answer: Mutex::new(None),
            publications: Default::default(),
            publisher_bwe: Default::default(),
            egress_estimate: AtomicU64::new(0),
        });

        let (event_tx, event_rx) = mpsc::unbounded_channel();
        let _ = event_tx.send(RoomEvent::Connected {
            participants: initial_participants,
        });

        let driver_cancel = Arc::new(tokio::sync::Notify::new());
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
                driver_cancel,
            },
            event_rx,
        ))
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
        self.publish(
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
        self.publish(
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

    async fn publish(&self, request: TrackRequest, muted: bool) -> Result<PublishedTrack> {
        let _guard = self.shared.publish_lock.lock().await;
        let track = self.shared.publications.lock().unwrap().reserve();
        let route = self
            .shared
            .add_track(&publications::cid(track, &request), &request, muted)
            .await?;
        self.shared
            .publications
            .lock()
            .unwrap()
            .insert(track, request, route, muted);
        Ok(track)
    }

    pub async fn unpublish_track(&self, track: PublishedTrack) -> Result<()> {
        let _guard = self.shared.publish_lock.lock().await;
        let route = self.shared.publications.lock().unwrap().remove(track);
        match route {
            Some(route) => self.shared.remove_track(route.mid).await,
            None => Ok(()),
        }
    }

    pub async fn set_track_muted(&self, track: PublishedTrack, muted: bool) {
        // The capture gate has already switched. Serialize the server update
        // with rerouting so it always uses the new SID after a rejoin.
        let _guard = self.shared.publish_lock.lock().await;
        let sid = self
            .shared
            .publications
            .lock()
            .unwrap()
            .set_muted(track, muted);
        let Some(sid) = sid else {
            return;
        };
        let signal = self.shared.state.read().await.signal.clone();
        let _ = signal
            .send(proto::signal_request::Message::Mute(
                proto::MuteTrackRequest { sid: sid.0, muted },
            ))
            .await;
    }

    pub async fn set_subscribed(
        &self,
        participant_sid: &str,
        track_sid: &TrackSid,
        subscribe: bool,
    ) {
        let signal = self.shared.state.read().await.signal.clone();
        {
            let mut session = self.shared.session.lock().unwrap();
            if subscribe != self.shared.auto_subscribe {
                session.exceptions.insert(track_sid.0.clone());
            } else {
                session.exceptions.remove(&track_sid.0);
            }
            if !subscribe {
                session.disabled.remove(&track_sid.0);
            }
        }
        let req = proto::UpdateSubscription {
            track_sids: vec![track_sid.0.clone()],
            subscribe,
            participant_tracks: vec![proto::ParticipantTracks {
                participant_sid: participant_sid.to_owned(),
                track_sids: vec![track_sid.0.clone()],
            }],
        };
        let _ = signal
            .send(proto::signal_request::Message::Subscription(req))
            .await;
    }

    pub async fn set_track_enabled(&self, track_sid: &TrackSid, enabled: bool) {
        let signal = self.shared.state.read().await.signal.clone();
        {
            let mut session = self.shared.session.lock().unwrap();
            if enabled {
                session.disabled.remove(&track_sid.0);
            } else {
                session.disabled.insert(track_sid.0.clone());
            }
        }
        let req = proto::UpdateTrackSettings {
            track_sids: vec![track_sid.0.clone()],
            disabled: !enabled,
            quality: proto::VideoQuality::High as i32,
            ..Default::default()
        };
        let _ = signal
            .send(proto::signal_request::Message::TrackSetting(req))
            .await;
    }

    pub fn video_ready(&self, track: PublishedTrack) -> bool {
        self.shared.state.try_read().is_ok_and(|s| {
            s.publisher.video_ready()
                && self
                    .shared
                    .publications
                    .lock()
                    .unwrap()
                    .route(track)
                    .is_some()
        })
    }
    pub fn video_needs_sync(&self) -> bool {
        self.shared
            .state
            .try_read()
            .is_ok_and(|s| s.publisher.video_needs_sync())
    }

    /// Sends an encoded video/audio frame (applying LiveKit E2EE automatically if configured).
    /// Frames sent while a rejoin publishes the track again are dropped.
    pub fn write_frame(
        &self,
        track: &PublishedTrack,
        rtp_time: MediaTime,
        data: Arc<[u8]>,
        permission: crate::voice::lifecycle::Transmission,
    ) {
        if !permission.allowed() {
            return;
        }
        // Resolve the route and peer under the same session guard.
        let Ok(st) = self.shared.state.try_read() else {
            return;
        };
        let Some((mid, pt, codec)) = self
            .shared
            .publications
            .lock()
            .unwrap()
            .route(*track)
            .map(|(route, codec)| (route.mid, route.pt, codec))
        else {
            return;
        };
        let keyframe = match &permission {
            crate::voice::lifecycle::Transmission::Video(_, key) => Some(*key),
            _ => None,
        };
        let payload = match &self.shared.e2ee {
            Some(cryptor) => match cryptor.encrypt(codec, rtp_time.numer() as u32, &data) {
                Some(encrypted) => Arc::from(encrypted.into_boxed_slice()),
                None => {
                    if keyframe.is_some() {
                        st.publisher.video_lost();
                    }
                    return;
                }
            },
            None => data,
        };
        st.publisher.write_frame(EncodedFrame {
            permission,
            keyframe,
            mid,
            pt,
            wallclock: Instant::now(),
            rtp_time,
            data: payload,
        });
    }

    pub fn request_keyframe(&self, mid: Mid) {
        if let Ok(st) = self.shared.state.try_read() {
            st.subscriber.request_keyframe(mid);
        }
    }

    /// The bandwidth str0m estimates the publisher can send, once known.
    pub fn egress_estimate(&self) -> Option<u64> {
        Some(self.shared.egress_estimate.load(Ordering::Relaxed)).filter(|&bps| bps > 0)
    }

    pub fn set_publisher_bwe(&self, minimum_bps: u64, desired_bps: u64) {
        *self.shared.publisher_bwe.lock().unwrap() = Some((minimum_bps, desired_bps));
        if let Ok(st) = self.shared.state.try_read() {
            st.publisher.set_bwe_bitrates(minimum_bps, desired_bps);
        }
    }

    pub async fn close(&self) {
        self.driver_cancel.notify_one();
        self.shared.cancel_negotiation().await;
        let st = self.shared.state.read().await;
        st.publisher.shutdown();
        st.subscriber.shutdown();
        st.signal.close().await;
    }
}

impl RoomShared {
    async fn cancel_negotiation(&self) {
        self.pending_tracks.lock().await.clear();
        self.pending_answer.lock().await.take();
    }

    async fn add_track(&self, cid: &str, request: &TrackRequest, muted: bool) -> Result<Route> {
        let (signal, publisher) = {
            let st = self.state.read().await;
            (st.signal.clone(), st.publisher.clone())
        };

        let (mid, offer_sdp) = publisher
            .add_media_and_offer(
                request.kind(),
                Direction::SendOnly,
                Some(request.stream().to_owned()),
                Some(cid.to_owned()),
            )
            .await?;
        let codec = request.codec();
        let offer_sdp = match request.kind() {
            MediaKind::Video => prioritize_video_codec_in_sdp(&offer_sdp, mid.as_ref(), codec),
            MediaKind::Audio => offer_sdp,
        };

        let (track_tx, track_rx) = oneshot::channel();
        self.pending_tracks
            .lock()
            .await
            .insert(cid.to_owned(), track_tx);
        signal
            .send(proto::signal_request::Message::AddTrack(request.add_track(
                cid,
                muted,
                self.e2ee.is_some(),
            )))
            .await?;
        let track_info = tokio::time::timeout(Duration::from_secs(10), track_rx)
            .await
            .inspect_err(|_| signal.abort())
            .context("timed out waiting for TrackPublished")?
            .context("TrackPublished channel closed")?;

        self.negotiate_publisher_offer(&signal, &publisher, offer_sdp)
            .await?;

        let pt = publisher
            .negotiated_pt(mid, codec)
            .await
            .ok_or_else(|| anyhow!("{codec} was not negotiated in the publisher's SDP answer"))?;
        Ok(Route {
            sid: TrackSid(track_info.sid.clone()),
            info: track_info,
            mid,
            pt,
        })
    }

    async fn remove_track(&self, mid: Mid) -> Result<()> {
        let (signal, publisher) = {
            let st = self.state.read().await;
            (st.signal.clone(), st.publisher.clone())
        };
        let offer_sdp = publisher.deactivate_media_and_offer(mid).await?;
        self.negotiate_publisher_offer(&signal, &publisher, offer_sdp)
            .await
    }

    /// The new session after a rejoin knows none of our tracks.
    async fn republish(&self, tracks: Vec<publications::Unrouted>) -> Result<()> {
        for track in tracks {
            match self
                .add_track(&track.cid(), &track.request, track.muted)
                .await
            {
                Ok(route) => {
                    if track.request.kind() == MediaKind::Video {
                        self.state.read().await.publisher.video_lost();
                    }
                    let unpublished = self
                        .publications
                        .lock()
                        .unwrap()
                        .reroute(track.track, route);
                    if let Some(route) = unpublished {
                        self.remove_track(route.mid).await.ok();
                    }
                }
                Err(error) => {
                    return Err(error.context(format!("republishing {}", track.request.name())));
                }
            }
        }
        let bwe = *self.publisher_bwe.lock().unwrap();
        if let Some((minimum, desired)) = bwe {
            self.state
                .read()
                .await
                .publisher
                .set_bwe_bitrates(minimum, desired);
        }
        Ok(())
    }

    async fn resume(&self) -> Result<SignalEvents> {
        let _guard = self
            .publish_lock
            .try_lock()
            .context("publication in progress")?;
        let (sid, token, sync) = {
            let session = self.session.lock().unwrap();
            let tracks = self.publications.lock().unwrap().snapshot();
            (
                session.sid.clone(),
                session.token.clone(),
                session.sync(self.auto_subscribe, tracks),
            )
        };
        anyhow::ensure!(!sid.is_empty(), "no session to resume");
        let (client, events) =
            SignalClient::resume(&self.url, &token, self.auto_subscribe, &sid, sync).await?;
        let mut st = self.state.write().await;
        st.signal.abort();
        st.signal = client;
        Ok(events)
    }

    async fn negotiate_publisher_offer(
        &self,
        signal: &SignalClient,
        publisher: &RtcPeer,
        offer_sdp: String,
    ) -> Result<()> {
        let (ans_tx, ans_rx) = oneshot::channel();
        *self.pending_answer.lock().await = Some(ans_tx);

        signal
            .send(proto::signal_request::Message::Offer(
                proto::SessionDescription {
                    r#type: "offer".to_owned(),
                    sdp: offer_sdp,
                    ..Default::default()
                },
            ))
            .await?;

        send_trickles(
            signal,
            &publisher.local_candidates_sdp(),
            proto::SignalTarget::Publisher,
        )
        .await;

        let answer_sdp = tokio::time::timeout(Duration::from_secs(10), ans_rx)
            .await
            .inspect_err(|_| signal.abort())
            .context("timed out waiting for publisher SDP answer")?
            .context("publisher answer channel closed")?;

        publisher.accept_answer(answer_sdp).await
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
    let identity = ParticipantIdentity(p.identity.clone());
    let mut publications = HashMap::new();
    for track in &p.tracks {
        let sid = TrackSid(track.sid.clone());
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
