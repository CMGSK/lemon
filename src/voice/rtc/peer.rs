//! Async Tokio driver around a single sans-I/O `str0m::Rtc` PeerConnection.
//!
//! Strictly upholds str0m's single-mutation invariant: every mutation of `Rtc`
//! is immediately followed by draining `poll_output()` until `Output::Timeout`.

use crate::voice::lifecycle::Transmission;
use std::net::IpAddr;
use std::sync::{
    Arc,
    atomic::{AtomicU64, Ordering},
};
use std::time::{Duration, Instant};

use anyhow::{Context, Result, anyhow};
use str0m::bwe::{Bitrate, BweKind};
use str0m::change::{SdpAnswer, SdpOffer, SdpPendingOffer};
use str0m::format::Codec;
use str0m::media::{Direction, KeyframeRequestKind, MediaData, MediaKind, MediaTime, Mid, Pt};

use str0m::stats::{MediaIngressStats, PeerStats};
use str0m::{Candidate, Event, Input, Output, Rtc, RtcConfig};

use tokio::sync::{mpsc, oneshot};

use super::ice::{IceTransport, Incoming};
use super::sdp::parse_offer_media_lines;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PeerRole {
    Publisher,
    Subscriber,
}

#[derive(Debug, Clone)]
pub struct AddedMediaInfo {
    pub mid: Mid,
    pub kind: MediaKind,
    pub stream_id: String,
    pub track_id: String,
}

#[derive(Debug)]
pub enum PeerEvent {
    Connected,
    LocalCandidate(String),
    MediaAdded(AddedMediaInfo),
    /// The remote side resumed sending on an existing m-line, as the SFU does
    /// when it reuses a transceiver for a resubscribed track.
    MediaResumed(AddedMediaInfo),
    /// The remote side stopped sending on an m-line.
    MediaPaused {
        mid: Mid,
    },
    MediaData(Box<MediaData>, MediaLease),
    KeyframeRequest {
        mid: Mid,
    },
    BweEstimate(u64),
    IngressStats(MediaIngressStats),
    PeerStats(PeerStats, bool),
}

// A late keyframe from before a drop must not clear a newer recovery request.
#[derive(Default)]
struct Continuity(AtomicU64);
impl Continuity {
    fn epoch(&self) -> u64 {
        self.0.load(Ordering::Acquire)
    }
    fn lost(&self) {
        let _ = self.0.try_update(Ordering::AcqRel, Ordering::Acquire, |n| {
            Some(n.wrapping_add(2) | 1)
        });
    }
    fn synced(&self, epoch: u64) {
        let _ = self
            .0
            .compare_exchange(epoch, epoch & !1, Ordering::AcqRel, Ordering::Acquire);
    }
}

#[test]
fn old_keyframe_cannot_acknowledge_newer_loss() {
    let c = Continuity::default();
    c.lost();
    let first = c.epoch();
    c.lost();
    c.synced(first);
    assert_eq!(c.epoch() & 1, 1);
    c.synced(c.epoch());
    assert_eq!(c.epoch() & 1, 0);
}

pub struct EncodedFrame {
    pub permission: Transmission,
    pub keyframe: Option<bool>,
    pub mid: Mid,
    pub pt: Pt,
    pub wallclock: Instant,
    pub rtp_time: MediaTime,
    pub data: Arc<[u8]>,
}

enum PeerCmd {
    AddMediaAndOffer {
        kind: MediaKind,
        dir: Direction,
        stream_id: Option<String>,
        track_id: Option<String>,
        reply: oneshot::Sender<Result<(Mid, String)>>,
    },
    DeactivateMediaAndOffer {
        mid: Mid,
        reply: oneshot::Sender<Result<String>>,
    },
    AcceptOffer {
        sdp: String,
        reply: oneshot::Sender<Result<String>>,
    },
    AcceptAnswer {
        sdp: String,
        reply: oneshot::Sender<Result<()>>,
    },
    AddRemoteCandidate {
        candidate: String,
    },
    WriteFrame(
        EncodedFrame,
        tokio::sync::OwnedSemaphorePermit,
        Arc<Continuity>,
        u64,
    ),
    RequestKeyframe {
        mid: Mid,
    },
    SetBweBitrates {
        minimum: u64,
        desired: u64,
    },
    NegotiatedPt {
        mid: Mid,
        codec: Codec,
        reply: oneshot::Sender<Option<Pt>>,
    },
    Shutdown,
}

// The permit follows a frame through both event queues to the decoder.
// Charging at least 64 KiB also caps the number of small packets at 256.
#[derive(Debug)]
pub struct MediaLease {
    _permit: tokio::sync::OwnedSemaphorePermit,
    pub received: Instant,
}

impl MediaLease {
    fn acquire(budget: &Arc<tokio::sync::Semaphore>, len: usize) -> Option<Self> {
        let bytes = u32::try_from(len).ok()?.max(64 * 1024);
        Some(Self {
            _permit: budget.clone().try_acquire_many_owned(bytes).ok()?,
            received: Instant::now(),
        })
    }
}

#[test]
fn media_budget_limits_bytes_and_small_packets_until_consumed() {
    let budget = Arc::new(tokio::sync::Semaphore::new(128 * 1024));
    assert!(MediaLease::acquire(&budget, 128 * 1024 + 1).is_none());
    let first = MediaLease::acquire(&budget, 1).unwrap();
    let second = MediaLease::acquire(&budget, 1).unwrap();
    assert!(MediaLease::acquire(&budget, 1).is_none());
    drop((first, second));
    assert!(MediaLease::acquire(&budget, 128 * 1024).is_some());
}

struct PeerOutput {
    candidates: Arc<std::sync::Mutex<Vec<String>>>,
    events: mpsc::UnboundedSender<PeerEvent>,
    budget: Arc<tokio::sync::Semaphore>,
    lost: std::collections::HashSet<Mid>,
}

impl PeerOutput {
    fn add_candidate(&self, rtc: &mut Rtc, candidate: Candidate) {
        let sdp = candidate.to_sdp_string();
        rtc.add_local_candidate(candidate);
        self.candidates.lock().unwrap().push(sdp.clone());
        self.send(PeerEvent::LocalCandidate(sdp));
    }
    fn send(&self, event: PeerEvent) {
        let _ = self.events.send(event);
    }

    fn media(&mut self, mut data: MediaData) {
        let Some(lease) = MediaLease::acquire(&self.budget, data.data.len()) else {
            self.lost.insert(data.mid);
            return;
        };
        data.contiguous &= !self.lost.remove(&data.mid);
        self.send(PeerEvent::MediaData(Box::new(data), lease));
    }
}

/// Handle to a running `str0m::Rtc` peer task.
#[derive(Clone)]
pub struct RtcPeer {
    cmd_tx: mpsc::Sender<PeerCmd>,
    video: Arc<tokio::sync::Semaphore>,
    audio: Arc<tokio::sync::Semaphore>,
    continuity: Arc<Continuity>,
    local_candidates_sdp: Arc<std::sync::Mutex<Vec<String>>>,
}

impl RtcPeer {
    /// Start with a host candidate and trickle STUN and TURN results as they arrive.
    pub async fn spawn(
        role: PeerRole,
        bind_ip: IpAddr,
        servers: &[livekit_protocol::IceServer],
        initial_bwe_bps: Option<u64>,
    ) -> Result<(Self, mpsc::UnboundedReceiver<PeerEvent>)> {
        let (transport, host_candidate) = IceTransport::bind(bind_ip, servers).await?;
        let mut cfg = RtcConfig::new()
            .set_stats_interval(Some(Duration::from_secs(1)))
            .set_reordering_size_video(512)
            .set_send_buffer_video(2048)
            .clear_codecs()
            .enable_opus(true, true)
            .enable_h264(true)
            .enable_vp9(true)
            .enable_av1(true)
            .enable_vp8(true);

        if let Some(bps) = initial_bwe_bps {
            cfg = cfg.enable_bwe(Some(Bitrate::bps(bps)));
        }

        let mut rtc = cfg.build(Instant::now());
        let local_candidates_sdp = vec![host_candidate.to_sdp_string()];
        rtc.add_local_candidate(host_candidate);

        let local_candidates_sdp = Arc::new(std::sync::Mutex::new(local_candidates_sdp));
        let (cmd_tx, cmd_rx) = mpsc::channel(64);
        let (events, event_rx) = mpsc::unbounded_channel();
        let event_tx = PeerOutput {
            events,
            candidates: local_candidates_sdp.clone(),
            budget: Arc::new(tokio::sync::Semaphore::new(16 * 1024 * 1024)),
            lost: Default::default(),
        };

        tokio::spawn(run_peer_loop(role, rtc, transport, cmd_rx, event_tx));

        Ok((
            Self {
                cmd_tx,
                video: Arc::new(tokio::sync::Semaphore::new(8)),
                audio: Arc::new(tokio::sync::Semaphore::new(12)),
                continuity: Default::default(),
                local_candidates_sdp,
            },
            event_rx,
        ))
    }

    pub fn local_candidates_sdp(&self) -> Vec<String> {
        self.local_candidates_sdp.lock().unwrap().clone()
    }

    pub async fn add_media_and_offer(
        &self,
        kind: MediaKind,
        dir: Direction,
        stream_id: Option<String>,
        track_id: Option<String>,
    ) -> Result<(Mid, String)> {
        let (tx, rx) = oneshot::channel();
        self.cmd_tx
            .send(PeerCmd::AddMediaAndOffer {
                kind,
                dir,
                stream_id,
                track_id,
                reply: tx,
            })
            .await
            .map_err(|_| anyhow!("peer command queue closed"))?;
        rx.await.context("peer task dropped before offer reply")?
    }

    pub async fn deactivate_media_and_offer(&self, mid: Mid) -> Result<String> {
        let (tx, rx) = oneshot::channel();
        self.cmd_tx
            .send(PeerCmd::DeactivateMediaAndOffer { mid, reply: tx })
            .await
            .map_err(|_| anyhow!("peer command queue closed"))?;
        rx.await
            .context("peer task dropped before deactivate offer reply")?
    }

    pub async fn accept_offer(&self, sdp: String) -> Result<String> {
        let (tx, rx) = oneshot::channel();
        self.cmd_tx
            .send(PeerCmd::AcceptOffer { sdp, reply: tx })
            .await
            .map_err(|_| anyhow!("peer command queue closed"))?;
        rx.await.context("peer task dropped before answer reply")?
    }

    pub async fn accept_answer(&self, sdp: String) -> Result<()> {
        let (tx, rx) = oneshot::channel();
        self.cmd_tx
            .send(PeerCmd::AcceptAnswer { sdp, reply: tx })
            .await
            .map_err(|_| anyhow!("peer command queue closed"))?;
        rx.await
            .context("peer task dropped before accept_answer reply")?
    }

    pub fn add_remote_candidate(&self, candidate: String) {
        let _ = self
            .cmd_tx
            .try_send(PeerCmd::AddRemoteCandidate { candidate });
    }

    pub fn video_ready(&self) -> bool {
        self.video.available_permits() > 0 && self.cmd_tx.capacity() > 8
    }
    pub fn video_needs_sync(&self) -> bool {
        self.continuity.epoch() & 1 != 0
    }
    pub fn video_lost(&self) {
        self.continuity.lost();
    }

    pub fn write_frame(&self, frame: EncodedFrame) {
        let video = frame.keyframe.is_some();
        let budget = if video { &self.video } else { &self.audio };
        let epoch = self.continuity.epoch();
        if self.cmd_tx.capacity() > 8
            && let Ok(permit) = budget.clone().try_acquire_owned()
            && self
                .cmd_tx
                .try_send(PeerCmd::WriteFrame(
                    frame,
                    permit,
                    self.continuity.clone(),
                    epoch,
                ))
                .is_ok()
        {
            return;
        }
        if video {
            self.video_lost();
        }
    }

    pub fn request_keyframe(&self, mid: Mid) {
        let _ = self.cmd_tx.try_send(PeerCmd::RequestKeyframe { mid });
    }

    pub fn set_bwe_bitrates(&self, minimum: u64, desired: u64) {
        let _ = self
            .cmd_tx
            .try_send(PeerCmd::SetBweBitrates { minimum, desired });
    }

    pub async fn negotiated_pt(&self, mid: Mid, codec: Codec) -> Option<Pt> {
        let (tx, rx) = oneshot::channel();
        self.cmd_tx
            .send(PeerCmd::NegotiatedPt {
                mid,
                codec,
                reply: tx,
            })
            .await
            .ok()?;
        rx.await.ok().flatten()
    }

    pub fn shutdown(&self) {
        let _ = self.cmd_tx.try_send(PeerCmd::Shutdown);
    }
}

async fn drain_outputs(
    role: PeerRole,
    rtc: &mut Rtc,
    transport: &mut IceTransport,
    event_tx: &mut PeerOutput,
) -> Result<Instant> {
    loop {
        match rtc.poll_output()? {
            Output::Timeout(t) => return Ok(t),
            Output::Transmit(tx) => transport.send(tx).await,
            Output::Event(ev) => match ev {
                Event::IceConnectionStateChange(state) => {
                    if super::signal::voice_debug() {
                        eprintln!("voice: {role:?} ICE state {state:?}");
                    }
                    transport.observe(state);
                }
                Event::Connected => {
                    event_tx.send(PeerEvent::Connected);
                }
                Event::MediaAdded(added) => {
                    event_tx.lost.remove(&added.mid);
                    let (stream_id, track_id) = rtc
                        .media(added.mid)
                        .map(|media| (media.stream_id().to_owned(), media.track_id().to_owned()))
                        .unwrap_or_default();
                    event_tx.send(PeerEvent::MediaAdded(AddedMediaInfo {
                        mid: added.mid,
                        kind: added.kind,
                        stream_id,
                        track_id,
                    }));
                }
                Event::MediaChanged(changed) => {
                    let event = match rtc.media(changed.mid) {
                        Some(media) if changed.direction.is_receiving() => {
                            event_tx.lost.remove(&changed.mid);
                            PeerEvent::MediaResumed(AddedMediaInfo {
                                mid: changed.mid,
                                kind: media.kind(),
                                stream_id: media.stream_id().to_owned(),
                                track_id: media.track_id().to_owned(),
                            })
                        }
                        _ => {
                            event_tx.lost.remove(&changed.mid);
                            // LiveKit can reuse the MID with a different SSRC. str0m's
                            // MID-only PLI lookup otherwise may select the old receiver.
                            let mut direct = rtc.direct_api();
                            while let Some(stream) = direct.stream_rx_by_mid(changed.mid, None) {
                                let ssrc = stream.ssrc();
                                if !direct.remove_stream_rx(ssrc) {
                                    break;
                                }
                            }
                            PeerEvent::MediaPaused { mid: changed.mid }
                        }
                    };
                    event_tx.send(event);
                }
                Event::MediaData(data) => {
                    event_tx.media(data);
                }
                Event::KeyframeRequest(req) => {
                    event_tx.send(PeerEvent::KeyframeRequest { mid: req.mid });
                }
                Event::EgressBitrateEstimate(BweKind::Twcc { estimate, .. })
                | Event::EgressBitrateEstimate(BweKind::Remb { estimate, .. }) => {
                    event_tx.send(PeerEvent::BweEstimate(estimate.as_u64()));
                }
                Event::MediaIngressStats(s) => {
                    event_tx.send(PeerEvent::IngressStats(s));
                }
                Event::PeerStats(s) => {
                    let relayed = s
                        .selected_candidate_pair
                        .as_ref()
                        .is_some_and(|pair| transport.relayed(pair.local.addr));
                    event_tx.send(PeerEvent::PeerStats(s, relayed));
                }
                _ => {}
            },
        }
    }
}

/// Returns `false` when the peer loop should shut down.
fn handle_cmd(
    rtc: &mut Rtc,
    pending_offer: &mut Option<SdpPendingOffer>,
    event_tx: &mut PeerOutput,
    cmd: PeerCmd,
) -> bool {
    match cmd {
        PeerCmd::AddMediaAndOffer {
            kind,
            dir,
            stream_id,
            track_id,
            reply,
        } => {
            let mut change = rtc.sdp_api();
            let mid = change.add_media(kind, dir, stream_id, track_id, None);
            match change.apply() {
                Some((offer, pending)) => {
                    *pending_offer = Some(pending);
                    let _ = reply.send(Ok((mid, offer.to_sdp_string())));
                }
                None => {
                    let _ = reply.send(Err(anyhow!("sdp_api().apply() returned None")));
                }
            }
        }
        PeerCmd::DeactivateMediaAndOffer { mid, reply } => {
            let mut change = rtc.sdp_api();
            change.set_direction(mid, Direction::Inactive);
            match change.apply() {
                Some((offer, pending)) => {
                    *pending_offer = Some(pending);
                    let _ = reply.send(Ok(offer.to_sdp_string()));
                }
                None => {
                    let _ = reply.send(Err(anyhow!("deactivate apply() returned None")));
                }
            }
        }
        PeerCmd::AcceptOffer { sdp, reply } => {
            let res = SdpOffer::from_sdp_string(&sdp)
                .map_err(|e| anyhow!("parse remote offer: {e}"))
                .and_then(|offer| {
                    // str0m's in-place `update_media` keeps an existing m-line's
                    // old `msid`, `remote_pts`, and depayloader `last_processed`
                    // sequence number when the SFU reactivates or reassigns a MID
                    // for a new track/SSRC. Removing the retired `Media` before
                    // `accept_offer` lets str0m recreate it cleanly at the same
                    // SDP m-line index with fresh state and emit `MediaAdded`.
                    let mut replaced_active = Vec::new();
                    for line in parse_offer_media_lines(&sdp) {
                        if !line.receiving {
                            continue;
                        }
                        let mid = Mid::from(line.mid.as_str());
                        let Some(existing) = rtc.media(mid) else {
                            continue;
                        };
                        let was_receiving = existing.direction().is_receiving();
                        let msid_changed = line.msid.as_ref().is_some_and(|(stream, track)| {
                            stream != existing.stream_id() || track != existing.track_id()
                        });
                        let ssrc_changed = !line.ssrcs.is_empty() && {
                            let current_ssrc = rtc
                                .direct_api()
                                .stream_rx_by_mid(mid, None)
                                .map(|s| *s.ssrc());
                            current_ssrc.is_none_or(|ssrc| !line.ssrcs.contains(&ssrc))
                        };
                        if !was_receiving || msid_changed || ssrc_changed {
                            if was_receiving {
                                replaced_active.push(mid);
                            }
                            rtc.direct_api().remove_media(mid);
                        }
                    }
                    let answer = rtc
                        .sdp_api()
                        .accept_offer(offer)
                        .map(|ans| ans.to_sdp_string())
                        .map_err(|e| anyhow!("accept_offer: {e}"))?;
                    for mid in replaced_active {
                        event_tx.lost.remove(&mid);
                        event_tx.send(PeerEvent::MediaPaused { mid });
                    }
                    Ok(answer)
                });
            let _ = reply.send(res);
        }
        PeerCmd::AcceptAnswer { sdp, reply } => {
            let res = match pending_offer.take() {
                Some(pending) => SdpAnswer::from_sdp_string(&sdp)
                    .map_err(|e| anyhow!("parse remote answer: {e}"))
                    .and_then(|ans| {
                        rtc.sdp_api()
                            .accept_answer(pending, ans)
                            .map_err(|e| anyhow!("accept_answer: {e}"))
                    }),
                None => Err(anyhow!("no pending offer for accept_answer")),
            };
            let _ = reply.send(res);
        }
        PeerCmd::AddRemoteCandidate { candidate } => {
            if !candidate.trim().is_empty()
                && let Ok(cand) = Candidate::from_sdp_string(&candidate)
            {
                rtc.add_remote_candidate(cand);
            }
        }
        PeerCmd::WriteFrame(frame, _permit, continuity, epoch) => {
            if !frame.permission.allowed() {
                return true;
            }
            if frame.keyframe == Some(false) && continuity.epoch() & 1 != 0 {
                return true;
            }
            let sent = frame.wallclock.elapsed() < Duration::from_millis(150)
                && rtc.writer(frame.mid).is_some_and(|writer| {
                    writer
                        .write(frame.pt, frame.wallclock, frame.rtp_time, frame.data)
                        .is_ok()
                });
            if let Some(key) = frame.keyframe {
                if !sent {
                    continuity.lost();
                } else if key {
                    continuity.synced(epoch);
                }
            }
        }
        PeerCmd::RequestKeyframe { mid } => {
            if let Some(mut writer) = rtc.writer(mid) {
                let result = writer.request_keyframe(None, KeyframeRequestKind::Pli);
                if let Err(e) = result {
                    eprintln!("voice: request keyframe failed: {e}");
                }
            }
        }
        PeerCmd::SetBweBitrates { minimum, desired } => {
            rtc.bwe()
                .set_bitrate(Bitrate::bps(minimum), Bitrate::bps(desired));
        }
        PeerCmd::NegotiatedPt { mid, codec, reply } => {
            let pt = rtc.writer(mid).and_then(|w| {
                w.payload_params()
                    .find(|p| p.spec().codec == codec)
                    .map(|p| p.pt())
            });
            let _ = reply.send(pt);
        }
        PeerCmd::Shutdown => return false,
    }
    true
}

async fn step_peer(
    role: PeerRole,
    rtc: &mut Rtc,
    transport: &mut IceTransport,
    event_tx: &mut PeerOutput,
) -> Option<Instant> {
    match drain_outputs(role, rtc, transport, event_tx).await {
        Ok(t) if rtc.is_alive() => Some(t),
        Ok(_) => None,
        Err(e) => {
            eprintln!("voice: str0m {role:?} poll_output error: {e}");
            None
        }
    }
}

async fn run_peer_loop(
    role: PeerRole,
    mut rtc: Rtc,
    mut transport: IceTransport,
    mut cmd_rx: mpsc::Receiver<PeerCmd>,
    mut event_tx: PeerOutput,
) {
    let mut pending_offer: Option<SdpPendingOffer> = None;

    let Some(mut next_timeout) = step_peer(role, &mut rtc, &mut transport, &mut event_tx).await
    else {
        return;
    };

    // Reuse a single pinned timer instead of allocating/cancelling a new
    // Tokio sleep on every one of 2,000+ UDP packets per second.
    let sleep = tokio::time::sleep_until(tokio::time::Instant::from_std(next_timeout));
    tokio::pin!(sleep);
    let mut armed_timeout = next_timeout;

    loop {
        let now = Instant::now();
        if next_timeout <= now {
            if let Err(e) = rtc.handle_input(Input::Timeout(now)) {
                eprintln!("voice: str0m {role:?} timeout error: {e}");
                return;
            }
            let Some(t) = step_peer(role, &mut rtc, &mut transport, &mut event_tx).await else {
                return;
            };
            next_timeout = t;
            continue;
        }

        if armed_timeout != next_timeout {
            sleep
                .as_mut()
                .reset(tokio::time::Instant::from_std(next_timeout));
            armed_timeout = next_timeout;
        }

        tokio::select! {
            input = transport.next() => {
                // A bounded burst amortizes polling while still draining str0m
                // immediately after each input and serving commands fairly.
                let mut incoming = input;
                for i in 0..64 {
                    match incoming {
                        Ok(Incoming::Candidate(candidate)) => event_tx.add_candidate(&mut rtc, candidate),
                        Ok(Incoming::Packet(packet)) => {
                            if let Err(e) = rtc.handle_input(Input::Receive(Instant::now(), packet)) {
                                eprintln!("voice: {role:?} receive: {e}");
                            }
                        }
                        Ok(Incoming::Ignored) => break,
                        Err(e) => {
                            eprintln!("voice: {role:?} transport: {e}");
                            return;
                        }
                    }
                    let Some(t) = step_peer(role, &mut rtc, &mut transport, &mut event_tx).await else { return };
                    next_timeout = t;
                    if i == 63 { break; }
                    match transport.try_direct().transpose() {
                        Some(next) => incoming = next,
                        None => break,
                    }
                }
            }
            cmd = cmd_rx.recv() => {
                let Some(first) = cmd else { return };
                // Limit the burst before dequeuing, so the seventeenth command
                // remains available for the next turn.
                let pending = std::iter::once(first).chain(std::iter::from_fn(|| cmd_rx.try_recv().ok()));
                for next in pending.take(16) {
                    if !handle_cmd(&mut rtc, &mut pending_offer, &mut event_tx, next) {
                        return;
                    }
                    let Some(t) = step_peer(role, &mut rtc, &mut transport, &mut event_tx).await else {
                        return;
                    };
                    next_timeout = t;
                }
            }
            _ = &mut sleep => {
                if let Err(e) = rtc.handle_input(Input::Timeout(Instant::now())) {
                    eprintln!("voice: str0m {role:?} timeout error: {e}");
                    return;
                }
                let Some(t) = step_peer(role, &mut rtc, &mut transport, &mut event_tx).await else {
                    return;
                };
                next_timeout = t;
            }
        }
    }
}

#[test]
fn saturated_video_reserves_audio_and_signals_recovery() {
    let (cmd_tx, mut rx) = mpsc::channel(64);
    let peer = RtcPeer {
        cmd_tx,
        audio: Arc::new(tokio::sync::Semaphore::new(1)),
        video: Arc::new(tokio::sync::Semaphore::new(1)),
        continuity: Default::default(),
        local_candidates_sdp: Default::default(),
    };
    let token = tokio_util::sync::CancellationToken::new();
    let frame = |keyframe| EncodedFrame {
        permission: match keyframe {
            Some(key) => Transmission::Video(token.clone(), key),
            None => Transmission::Desktop(token.clone()),
        },
        keyframe,
        mid: Mid::new(),
        pt: Pt::from(96),
        wallclock: Instant::now(),
        rtp_time: MediaTime::new(0, str0m::media::Frequency::NINETY_KHZ),
        data: Arc::from([1]),
    };
    peer.write_frame(frame(Some(true)));
    assert!(!peer.video_ready());
    peer.write_frame(frame(Some(false)));
    assert!(peer.video_needs_sync());
    peer.write_frame(frame(None));
    let PeerCmd::WriteFrame(_, permit, continuity, epoch) = rx.try_recv().unwrap() else {
        panic!()
    };
    drop(permit);
    continuity.synced(epoch);
    assert!(peer.video_needs_sync() && peer.video_ready());
    assert!(matches!(
        rx.try_recv().unwrap(),
        PeerCmd::WriteFrame(EncodedFrame { keyframe: None, .. }, ..)
    ));
    peer.write_frame(frame(Some(true)));
    let PeerCmd::WriteFrame(_, _, continuity, epoch) = rx.try_recv().unwrap() else {
        panic!()
    };
    continuity.synced(epoch);
    assert!(!peer.video_needs_sync());
}

#[test]
fn reused_subscriber_mid_refreshes_msid_and_emits_media_added() {
    let now = Instant::now();
    let mut offerer = Rtc::new(now);
    let mut change = offerer.sdp_api();
    let mid = change.add_media(
        MediaKind::Video,
        Direction::SendOnly,
        Some("PA_1|TR_first".into()),
        Some("TR_first".into()),
        None,
    );
    let (offer1, pending1) = change.apply().unwrap();
    let offer1_sdp = offer1.to_sdp_string();

    let mut subscriber = Rtc::new(now);
    let mut pending = None;
    let (events, mut event_rx) = mpsc::unbounded_channel();
    let mut output = PeerOutput {
        candidates: Default::default(),
        events,
        budget: Arc::new(tokio::sync::Semaphore::new(1024 * 1024)),
        lost: Default::default(),
    };

    let (tx, mut rx) = oneshot::channel();
    assert!(handle_cmd(
        &mut subscriber,
        &mut pending,
        &mut output,
        PeerCmd::AcceptOffer {
            sdp: offer1_sdp.clone(),
            reply: tx,
        },
    ));
    let ans1 = rx.try_recv().unwrap().unwrap();
    offerer
        .sdp_api()
        .accept_answer(pending1, SdpAnswer::from_sdp_string(&ans1).unwrap())
        .unwrap();
    assert_eq!(subscriber.media(mid).unwrap().track_id(), "TR_first");

    // Simulate LiveKit reusing the same MID for a brand-new track (and SSRC)
    // after pausing the previous one.
    let paused_sdp = offer1_sdp.replace("a=sendonly", "a=inactive");
    let (tx, mut rx) = oneshot::channel();
    assert!(handle_cmd(
        &mut subscriber,
        &mut pending,
        &mut output,
        PeerCmd::AcceptOffer {
            sdp: paused_sdp,
            reply: tx,
        },
    ));
    rx.try_recv().unwrap().unwrap();

    let reused_sdp = offer1_sdp
        .replace("PA_1|TR_first", "PA_1|TR_second")
        .replace("TR_first", "TR_second");
    let (tx, mut rx) = oneshot::channel();
    assert!(handle_cmd(
        &mut subscriber,
        &mut pending,
        &mut output,
        PeerCmd::AcceptOffer {
            sdp: reused_sdp,
            reply: tx,
        },
    ));
    rx.try_recv().unwrap().unwrap();
    assert_eq!(subscriber.media(mid).unwrap().track_id(), "TR_second");
    assert_eq!(subscriber.media(mid).unwrap().stream_id(), "PA_1|TR_second");

    // Directly replacing an active track on the same MID emits MediaPaused first
    // and refreshes msid on the recreated Media.
    let direct_replace_sdp = offer1_sdp
        .replace("PA_1|TR_first", "PA_1|TR_third")
        .replace("TR_first", "TR_third");
    let (tx, mut rx) = oneshot::channel();
    assert!(handle_cmd(
        &mut subscriber,
        &mut pending,
        &mut output,
        PeerCmd::AcceptOffer {
            sdp: direct_replace_sdp,
            reply: tx,
        },
    ));
    rx.try_recv().unwrap().unwrap();
    assert!(matches!(
        event_rx.try_recv().unwrap(),
        PeerEvent::MediaPaused { mid: paused } if paused == mid
    ));
    assert_eq!(subscriber.media(mid).unwrap().track_id(), "TR_third");
}
