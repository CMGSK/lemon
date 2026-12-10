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
use super::signal::{SignalClient, SignalEvent, SignalEvents};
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
    },
    KeyframeRequested(PublishedTrack),
    SubscriberIngressStats {
        track_sid: TrackSid,
        stats: MediaIngressStats,
    },
    SubscriberPeerStats(PeerStats),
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
    token: String,
    /// Ours, which LiveKit also lists in participant updates.
    local_identity: String,
    auto_subscribe: bool,
    e2ee: Option<Arc<FrameCryptor>>,
    state: RwLock<RoomState>,
    participants: RwLock<HashMap<ParticipantIdentity, RemoteParticipant>>,
    /// Serializes publisher SDP offer/answer exchanges so two publishes never collide.
    publish_lock: Mutex<()>,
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
        let e2ee = e2ee_key.map(|k| Arc::new(FrameCryptor::from_shared_key(k.as_bytes())));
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
            token: token.to_owned(),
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
            publish_lock: Mutex::new(()),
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
        tokio::spawn(run_room_driver(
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
        self.publish(TrackRequest::Video {
            name: name.to_owned(),
            source,
            codec,
            width: size.width,
            height: size.height,
            max_bitrate,
            stream: stream.to_owned(),
        })
        .await
    }

    pub async fn publish_audio_track(
        &self,
        name: &str,
        source: TrackSource,
        red: bool,
        stream: &str,
    ) -> Result<PublishedTrack> {
        self.publish(TrackRequest::Audio {
            name: name.to_owned(),
            source,
            red,
            stream: stream.to_owned(),
        })
        .await
    }

    async fn publish(&self, request: TrackRequest) -> Result<PublishedTrack> {
        let _guard = self.shared.publish_lock.lock().await;
        let track = self.shared.publications.lock().unwrap().reserve();
        let route = self
            .shared
            .add_track(&publications::cid(track, &request), &request, false)
            .await?;
        self.shared
            .publications
            .lock()
            .unwrap()
            .insert(track, request, route);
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
        signal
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
        let req = proto::UpdateSubscription {
            track_sids: vec![track_sid.0.clone()],
            subscribe,
            participant_tracks: vec![proto::ParticipantTracks {
                participant_sid: participant_sid.to_owned(),
                track_sids: vec![track_sid.0.clone()],
            }],
        };
        signal
            .send(proto::signal_request::Message::Subscription(req))
            .await;
    }

    pub async fn set_track_enabled(&self, track_sid: &TrackSid, enabled: bool) {
        let signal = self.shared.state.read().await.signal.clone();
        let req = proto::UpdateTrackSettings {
            track_sids: vec![track_sid.0.clone()],
            disabled: !enabled,
            quality: proto::VideoQuality::High as i32,
            ..Default::default()
        };
        signal
            .send(proto::signal_request::Message::TrackSetting(req))
            .await;
    }

    /// Sends an encoded video/audio frame (applying LiveKit E2EE automatically if configured).
    /// Frames sent while a rejoin publishes the track again are dropped.
    pub fn write_frame(&self, track: &PublishedTrack, rtp_time: MediaTime, data: Arc<[u8]>) {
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
        let payload = match &self.shared.e2ee {
            Some(cryptor) => match cryptor.encrypt(codec, rtp_time.numer() as u32, &data) {
                Some(encrypted) => Arc::from(encrypted.into_boxed_slice()),
                None => return,
            },
            None => data,
        };
        if let Ok(st) = self.shared.state.try_read() {
            st.publisher.write_frame(EncodedFrame {
                mid,
                pt,
                wallclock: Instant::now(),
                rtp_time,
                data: payload,
            });
        }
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
        let st = self.shared.state.read().await;
        st.publisher.shutdown();
        st.subscriber.shutdown();
        st.signal.close().await;
    }
}

impl RoomShared {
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
            .await;
        let track_info = tokio::time::timeout(Duration::from_secs(10), track_rx)
            .await
            .context("timed out waiting for TrackPublished")?
            .context("TrackPublished channel closed")?;

        self.negotiate_publisher_offer(&signal, &publisher, offer_sdp)
            .await?;

        let pt = publisher
            .negotiated_pt(mid, codec)
            .await
            .ok_or_else(|| anyhow!("{codec} was not negotiated in the publisher's SDP answer"))?;
        Ok(Route {
            sid: TrackSid(track_info.sid),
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
    async fn republish(&self) {
        let _guard = self.publish_lock.lock().await;
        let tracks = self.publications.lock().unwrap().unroute_all();
        for track in tracks {
            match self
                .add_track(&track.cid(), &track.request, track.muted)
                .await
            {
                Ok(route) => {
                    let unpublished = self
                        .publications
                        .lock()
                        .unwrap()
                        .reroute(track.track, route);
                    if let Some(route) = unpublished {
                        self.remove_track(route.mid).await.ok();
                    }
                }
                Err(error) => eprintln!(
                    "voice: could not publish {} again: {error:#}",
                    track.request.name()
                ),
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
            .await;

        send_trickles(
            signal,
            publisher.local_candidates_sdp(),
            proto::SignalTarget::Publisher,
        )
        .await;

        let answer_sdp = tokio::time::timeout(Duration::from_secs(10), ans_rx)
            .await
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
        .map_err(|e| anyhow!("livekit signal connect failed: {e}"))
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
    let bind_ip = stun::local_bind_ip(url);
    let stun_urls: Vec<String> = join_response
        .ice_servers
        .iter()
        .flat_map(|s| s.urls.iter().cloned())
        .collect();

    let (publisher, pub_events) =
        RtcPeer::spawn(PeerRole::Publisher, bind_ip, &stun_urls, Some(4_000_000)).await?;
    let (subscriber, sub_events) =
        RtcPeer::spawn(PeerRole::Subscriber, bind_ip, &stun_urls, None).await?;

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
            signal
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

async fn run_room_driver(
    shared: Arc<RoomShared>,
    mut signal_events: SignalEvents,
    mut pub_events: mpsc::UnboundedReceiver<PeerEvent>,
    mut sub_events: mpsc::UnboundedReceiver<PeerEvent>,
    event_tx: mpsc::UnboundedSender<RoomEvent>,
    cancel: Arc<tokio::sync::Notify>,
) {
    let mut decrypt_failures = 0u64;
    let mut mid_to_pub: HashMap<Mid, RemotePublication> = HashMap::new();
    loop {
        let disconnect_reason: Option<String> = loop {
            tokio::select! {
                biased;
                _ = cancel.notified() => return,
                ev = sub_events.recv() => match ev {
                    Some(PeerEvent::MediaAdded(info)) => {
                        handle_subscriber_media_added(&shared, &mut mid_to_pub, info, &event_tx).await;
                    }
                    Some(PeerEvent::MediaResumed(info)) => {
                        if !mid_to_pub.contains_key(&info.mid) {
                            handle_subscriber_media_added(&shared, &mut mid_to_pub, info, &event_tx).await;
                        }
                    }
                    Some(PeerEvent::MediaPaused { mid }) => {
                        if let Some(publication) = mid_to_pub.remove(&mid) {
                            let _ = event_tx.send(RoomEvent::TrackUnsubscribed { publication });
                        }
                    }
                    Some(PeerEvent::MediaData(mut data)) => {
                        if let Some(pub_info) = mid_to_pub.get(&data.mid) {
                            if let Some(cryptor) = &shared.e2ee {
                                let codec = data.params.spec().codec;
                                match cryptor.decrypt(codec, &data.data) {
                                    Some(plain) => data.data = Arc::from(plain.into_boxed_slice()),
                                    None => {
                                        decrypt_failures += 1;
                                        if decrypt_failures.is_power_of_two() {
                                            eprintln!(
                                                "voice: {decrypt_failures} frames failed to decrypt (last: {codec:?}, {} bytes from {})",
                                                data.data.len(),
                                                pub_info.sid.0,
                                            );
                                        }
                                        continue;
                                    }
                                }
                            }
                            let _ = event_tx.send(RoomEvent::MediaData {
                                track_sid: pub_info.sid.clone(),
                                data,
                            });
                        }
                    }
                    Some(PeerEvent::IngressStats(stats)) => {
                        if let Some(pub_info) = mid_to_pub.get(&stats.mid) {
                            let _ = event_tx.send(RoomEvent::SubscriberIngressStats {
                                track_sid: pub_info.sid.clone(),
                                stats,
                            });
                        }
                    }
                    Some(PeerEvent::PeerStats(stats)) => {
                        let _ = event_tx.send(RoomEvent::SubscriberPeerStats(stats));
                    }
                    Some(_) => {}
                    None => break Some("subscriber peer closed".to_owned()),
                },
                ev = pub_events.recv() => match ev {
                    Some(PeerEvent::KeyframeRequest { mid }) => {
                        let track = shared.publications.lock().unwrap().by_mid(mid);
                        if let Some(track) = track {
                            let _ = event_tx.send(RoomEvent::KeyframeRequested(track));
                        }
                    }
                    Some(PeerEvent::BweEstimate(bps)) => {
                        shared.egress_estimate.store(bps, Ordering::Relaxed);
                    }
                    Some(_) => {}
                    None => break Some("publisher peer closed".to_owned()),
                },
                sig = signal_events.recv() => match sig {
                    Some(SignalEvent::Message(msg)) => {
                        if let Some(reason) = handle_signal(*msg, &shared, &mut mid_to_pub, &event_tx).await {
                            break Some(reason);
                        }
                    }
                    Some(SignalEvent::Close(reason)) => {
                        break Some(reason);
                    }
                    None => {
                        break Some("signal stream closed".to_owned());
                    }
                },
            }
        };

        let Some(reason) = disconnect_reason else {
            return;
        };

        // Attempt full automatic rejoin (handles server restarts / transient drops).
        let _ = event_tx.send(RoomEvent::Reconnecting);
        {
            let st = shared.state.read().await;
            st.publisher.shutdown();
            st.subscriber.shutdown();
            st.signal.close().await;
        }

        let mut reconnected = None;
        for attempt in 0..8u32 {
            let backoff = Duration::from_millis(250 * (1u64 << attempt.min(4)));
            tokio::select! {
                _ = cancel.notified() => return,
                _ = tokio::time::sleep(backoff) => {}
            }
            if let Ok((sig, join_resp, sig_ev)) =
                connect_signal(&shared.url, &shared.token, shared.auto_subscribe).await
                && let Ok((p, p_ev, s, s_ev)) = spawn_peers(&shared.url, &join_resp).await
            {
                reconnected = Some((sig, join_resp, sig_ev, p, p_ev, s, s_ev));
                break;
            }
        }

        let Some((sig, join_resp, new_sig_ev, new_pub, new_pub_ev, new_sub, new_sub_ev)) =
            reconnected
        else {
            let _ = event_tx.send(RoomEvent::Disconnected(reason));
            return;
        };

        // Swap in the new session and refresh participant state.
        {
            let mut st = shared.state.write().await;
            st.signal = sig;
            st.publisher = new_pub;
            st.subscriber = new_sub;
        }
        // Until republished, the old session's mids mean nothing to the new one.
        shared.publications.lock().unwrap().unroute_all();
        tokio::spawn({
            let shared = shared.clone();
            async move { shared.republish().await }
        });
        mid_to_pub.clear();
        {
            let mut participants = shared.participants.write().await;
            participants.clear();
            for p in &join_resp.other_participants {
                let rp = participant_from_proto(p);
                participants.insert(rp.identity.clone(), rp);
            }
        }
        signal_events = new_sig_ev;
        pub_events = new_pub_ev;
        sub_events = new_sub_ev;

        let _ = event_tx.send(RoomEvent::Reconnected);
        let refreshed: Vec<RemoteParticipant> =
            shared.participants.read().await.values().cloned().collect();
        for p in refreshed {
            for pub_info in p.publications.values() {
                let _ = event_tx.send(RoomEvent::TrackPublished {
                    participant: p.clone(),
                    publication: pub_info.clone(),
                });
            }
        }
    }
}

async fn handle_subscriber_media_added(
    shared: &RoomShared,
    mid_to_pub: &mut HashMap<Mid, RemotePublication>,
    info: AddedMediaInfo,
    event_tx: &mpsc::UnboundedSender<RoomEvent>,
) {
    // LiveKit formats subscriber msid as `<participant_sid>|<track_sid>` or `track_id == track_sid`.
    let candidate_sids = [
        info.track_id.clone(),
        info.stream_id
            .split('|')
            .nth(1)
            .unwrap_or_default()
            .to_owned(),
    ];

    let found = {
        let participants = shared.participants.read().await;
        participants
            .values()
            .flat_map(|p| p.publications.values())
            .find(|pub_info| {
                candidate_sids
                    .iter()
                    .any(|sid| !sid.is_empty() && sid == pub_info.sid.as_str())
            })
            .cloned()
    };

    let publication = found.unwrap_or_else(|| RemotePublication {
        participant_sid: info
            .stream_id
            .split('|')
            .next()
            .unwrap_or_default()
            .to_owned(),
        participant_identity: ParticipantIdentity(info.stream_id.clone()),
        sid: TrackSid(if !info.track_id.is_empty() {
            info.track_id.clone()
        } else {
            format!("mid-{}", info.mid)
        }),
        kind: match info.kind {
            MediaKind::Video => TrackKind::Video,
            MediaKind::Audio => TrackKind::Audio,
        },
        source: TrackSource::Unknown,
    });

    if info.kind == MediaKind::Video {
        let sub = shared.state.read().await.subscriber.clone();
        sub.request_keyframe(info.mid);
    }

    mid_to_pub.insert(info.mid, publication.clone());

    let _ = event_tx.send(RoomEvent::TrackSubscribed {
        mid: info.mid,
        publication,
    });
}

/// Returns `Some(reason)` if the room should disconnect / trigger reconnect.
async fn handle_signal(
    msg: proto::signal_response::Message,
    shared: &RoomShared,
    mid_to_pub: &mut HashMap<Mid, RemotePublication>,
    event_tx: &mpsc::UnboundedSender<RoomEvent>,
) -> Option<String> {
    use proto::signal_response::Message;
    match msg {
        Message::Offer(desc) => {
            let (signal, subscriber) = {
                let st = shared.state.read().await;
                (st.signal.clone(), st.subscriber.clone())
            };
            match subscriber.accept_offer(desc.sdp).await {
                Ok(answer_sdp) => {
                    signal
                        .send(proto::signal_request::Message::Answer(
                            proto::SessionDescription {
                                r#type: "answer".to_owned(),
                                sdp: answer_sdp,
                                id: desc.id,
                                ..Default::default()
                            },
                        ))
                        .await;
                    send_trickles(
                        &signal,
                        subscriber.local_candidates_sdp(),
                        proto::SignalTarget::Subscriber,
                    )
                    .await;
                }
                Err(e) => eprintln!("voice: subscriber accept_offer failed: {e}"),
            }
        }
        Message::Answer(desc) => {
            if let Some(tx) = shared.pending_answer.lock().await.take() {
                let _ = tx.send(desc.sdp);
            }
        }
        Message::Trickle(trickle) => {
            if let Ok(init) = serde_json::from_str::<TrickleCandidateInit>(&trickle.candidate_init)
            {
                let st = shared.state.read().await;
                match proto::SignalTarget::try_from(trickle.target) {
                    Ok(proto::SignalTarget::Publisher) => {
                        st.publisher.add_remote_candidate(init.candidate);
                    }
                    Ok(proto::SignalTarget::Subscriber) => {
                        st.subscriber.add_remote_candidate(init.candidate);
                    }
                    Err(_) => {}
                }
            }
        }
        Message::TrackPublished(resp) => {
            if let Some(tx) = shared.pending_tracks.lock().await.remove(&resp.cid)
                && let Some(track) = resp.track
            {
                let _ = tx.send(track);
            }
        }
        Message::Update(update) => {
            handle_participant_update(shared, mid_to_pub, update.participants, event_tx).await;
        }
        Message::Leave(leave) => {
            let reason = proto::DisconnectReason::try_from(leave.reason)
                .map(|r| format!("{r:?}"))
                .unwrap_or_else(|_| "leave".to_owned());
            return Some(reason);
        }
        _ => {}
    }
    None
}

async fn handle_participant_update(
    shared: &RoomShared,
    mid_to_pub: &mut HashMap<Mid, RemotePublication>,
    updates: Vec<proto::ParticipantInfo>,
    event_tx: &mpsc::UnboundedSender<RoomEvent>,
) {
    for p in updates {
        if p.identity == shared.local_identity {
            continue;
        }
        let identity = ParticipantIdentity(p.identity.clone());
        let state = proto::participant_info::State::try_from(p.state)
            .unwrap_or(proto::participant_info::State::Active);

        if state == proto::participant_info::State::Disconnected {
            if let Some(prev) = shared.participants.write().await.remove(&identity) {
                for publication in prev.publications.values() {
                    unsubscribe_track(mid_to_pub, publication, event_tx);
                    let _ = event_tx.send(RoomEvent::TrackUnpublished {
                        participant: prev.clone(),
                        publication: publication.clone(),
                    });
                }
                let _ = event_tx.send(RoomEvent::ParticipantDisconnected(identity));
            }
            continue;
        }

        let next = participant_from_proto(&p);
        let prev = shared
            .participants
            .write()
            .await
            .insert(identity.clone(), next.clone());

        let prev_sids: HashSet<TrackSid> = prev
            .as_ref()
            .map(|old| old.publications.keys().cloned().collect())
            .unwrap_or_default();
        let next_sids: HashSet<TrackSid> = next.publications.keys().cloned().collect();

        // Newly published tracks.
        for sid in next_sids.difference(&prev_sids) {
            if let Some(publication) = next.publications.get(sid) {
                let _ = event_tx.send(RoomEvent::TrackPublished {
                    participant: next.clone(),
                    publication: publication.clone(),
                });
            }
        }

        // Unpublished tracks.
        if let Some(old) = prev {
            for sid in prev_sids.difference(&next_sids) {
                if let Some(publication) = old.publications.get(sid) {
                    unsubscribe_track(mid_to_pub, publication, event_tx);
                    let _ = event_tx.send(RoomEvent::TrackUnpublished {
                        participant: next.clone(),
                        publication: publication.clone(),
                    });
                }
            }
        }
    }
}

fn unsubscribe_track(
    mid_to_pub: &mut HashMap<Mid, RemotePublication>,
    publication: &RemotePublication,
    event_tx: &mpsc::UnboundedSender<RoomEvent>,
) {
    let mut removed = 0;
    mid_to_pub.retain(|_, p| {
        if p.sid == publication.sid {
            removed += 1;
            false
        } else {
            true
        }
    });
    for _ in 0..removed {
        let _ = event_tx.send(RoomEvent::TrackUnsubscribed {
            publication: publication.clone(),
        });
    }
}

/// Moves the requested video codec's payload types (and their RTX `apt` pairs)
/// to the front of the `m=video` line for `target_mid` so LiveKit SFU selects
/// that exact codec even when multiple codecs are enabled on the publisher PC.
fn prioritize_video_codec_in_sdp(sdp: &str, target_mid: &str, codec: Codec) -> String {
    let want = match codec {
        Codec::H264 => "H264",
        Codec::Vp9 => "VP9",
        Codec::Av1 => "AV1",
        Codec::Vp8 => "VP8",
        Codec::H265 => "H265",
        _ => return sdp.to_owned(),
    };
    let eol = if sdp.contains("\r\n") { "\r\n" } else { "\n" };
    let mut sections: Vec<Vec<&str>> = vec![Vec::new()];
    for line in sdp.split(eol) {
        if line.starts_with("m=") {
            sections.push(vec![line]);
        } else {
            sections.last_mut().unwrap().push(line);
        }
    }

    let mid_line = format!("a=mid:{target_mid}");
    let mut out = String::with_capacity(sdp.len());
    let mut first = true;
    for sec in sections {
        let rewritten_m = if sec.first().is_some_and(|l| l.starts_with("m=video "))
            && sec.iter().any(|&l| l == mid_line)
        {
            rewrite_video_m_line(&sec, want)
        } else {
            None
        };
        for (i, &line) in sec.iter().enumerate() {
            if !first {
                out.push_str(eol);
            }
            first = false;
            match (i, &rewritten_m) {
                (0, Some(m)) => out.push_str(m),
                _ => out.push_str(line),
            }
        }
    }
    out
}

fn rewrite_video_m_line(sec: &[&str], want: &str) -> Option<String> {
    let primary: Vec<&str> = sec
        .iter()
        .filter_map(|l| l.strip_prefix("a=rtpmap:")?.split_once(' '))
        .filter(|(_, enc)| {
            enc.split('/')
                .next()
                .is_some_and(|name| name.eq_ignore_ascii_case(want))
        })
        .map(|(pt, _)| pt)
        .collect();
    if primary.is_empty() {
        return None;
    }

    let mut prioritized: Vec<&str> = Vec::with_capacity(primary.len() * 2);
    for &pt in &primary {
        prioritized.push(pt);
        for l in sec {
            if let Some((rtx_pt, params)) =
                l.strip_prefix("a=fmtp:").and_then(|r| r.split_once(' '))
                && params
                    .split(';')
                    .any(|kv| kv.trim().strip_prefix("apt=") == Some(pt))
            {
                prioritized.push(rtx_pt);
            }
        }
    }

    let parts: Vec<&str> = sec[0].split_whitespace().collect();
    if parts.len() <= 3 {
        return None;
    }
    let mut m = format!("{} {} {}", parts[0], parts[1], parts[2]);
    for &pt in &prioritized {
        if parts[3..].contains(&pt) {
            m.push(' ');
            m.push_str(pt);
        }
    }
    for &pt in &parts[3..] {
        if !prioritized.contains(&pt) {
            m.push(' ');
            m.push_str(pt);
        }
    }
    Some(m)
}
