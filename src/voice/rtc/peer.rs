//! Async Tokio driver around a single sans-I/O `str0m::Rtc` PeerConnection.
//!
//! Strictly upholds str0m's single-mutation invariant: every mutation of `Rtc`
//! is immediately followed by draining `poll_output()` until `Output::Timeout`.

use std::net::{IpAddr, SocketAddr};
use std::sync::Arc;
use std::time::{Duration, Instant};

use anyhow::{Context, Result, anyhow};
use str0m::bwe::{Bitrate, BweKind};
use str0m::change::{SdpAnswer, SdpOffer, SdpPendingOffer};
use str0m::format::Codec;
use str0m::media::{Direction, KeyframeRequestKind, MediaData, MediaKind, MediaTime, Mid, Pt};
use str0m::net::{Protocol, Receive};
use str0m::stats::{MediaIngressStats, PeerStats};
use str0m::{Candidate, Event, Input, Output, Rtc, RtcConfig};
use tokio::net::UdpSocket;
use tokio::sync::{mpsc, oneshot};

use super::stun;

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
    MediaAdded(AddedMediaInfo),
    /// The remote side resumed sending on an existing m-line, as the SFU does
    /// when it reuses a transceiver for a resubscribed track.
    MediaResumed(AddedMediaInfo),
    /// The remote side stopped sending on an m-line.
    MediaPaused {
        mid: Mid,
    },
    MediaData(Box<MediaData>),
    KeyframeRequest {
        mid: Mid,
    },
    BweEstimate(u64),
    IngressStats(MediaIngressStats),
    PeerStats(PeerStats),
}

pub struct EncodedFrame {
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
    WriteFrame(EncodedFrame),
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

/// Handle to a running `str0m::Rtc` peer task.
#[derive(Clone)]
pub struct RtcPeer {
    cmd_tx: mpsc::UnboundedSender<PeerCmd>,
    local_candidates_sdp: Vec<String>,
}

impl RtcPeer {
    /// Spawns a new `str0m` peer bound to `bind_ip` (gathers host + optional STUN `srflx` candidates).
    pub async fn spawn(
        role: PeerRole,
        bind_ip: IpAddr,
        stun_urls: &[String],
        initial_bwe_bps: Option<u64>,
    ) -> Result<(Self, mpsc::UnboundedReceiver<PeerEvent>)> {
        let socket = UdpSocket::bind(SocketAddr::new(bind_ip, 0))
            .await
            .context("bind UDP socket for str0m peer")?;
        tune_udp_socket(&socket);
        let local_addr = socket.local_addr()?;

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
        let mut local_candidates_sdp = Vec::new();

        let host_candidate = Candidate::host(local_addr, Protocol::Udp)
            .map_err(|e| anyhow!("host candidate: {e}"))?;
        local_candidates_sdp.push(host_candidate.to_sdp_string());
        rtc.add_local_candidate(host_candidate);

        // For non-loopback rooms, gather a STUN server-reflexive candidate on the same socket.
        if !bind_ip.is_loopback()
            && !stun_urls.is_empty()
            && let Some(public_addr) = stun::discover_srflx(&socket, stun_urls).await
            && public_addr != local_addr
            && let Ok(srflx) = Candidate::server_reflexive(public_addr, local_addr, Protocol::Udp)
        {
            local_candidates_sdp.push(srflx.to_sdp_string());
            rtc.add_local_candidate(srflx);
        }

        let (cmd_tx, cmd_rx) = mpsc::unbounded_channel();
        let (event_tx, event_rx) = mpsc::unbounded_channel();

        tokio::spawn(run_peer_loop(
            role, rtc, socket, local_addr, cmd_rx, event_tx,
        ));

        Ok((
            Self {
                cmd_tx,
                local_candidates_sdp,
            },
            event_rx,
        ))
    }

    pub fn local_candidates_sdp(&self) -> &[String] {
        &self.local_candidates_sdp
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
            .map_err(|_| anyhow!("peer task gone"))?;
        rx.await.context("peer task dropped before offer reply")?
    }

    pub async fn deactivate_media_and_offer(&self, mid: Mid) -> Result<String> {
        let (tx, rx) = oneshot::channel();
        self.cmd_tx
            .send(PeerCmd::DeactivateMediaAndOffer { mid, reply: tx })
            .map_err(|_| anyhow!("peer task gone"))?;
        rx.await
            .context("peer task dropped before deactivate offer reply")?
    }

    pub async fn accept_offer(&self, sdp: String) -> Result<String> {
        let (tx, rx) = oneshot::channel();
        self.cmd_tx
            .send(PeerCmd::AcceptOffer { sdp, reply: tx })
            .map_err(|_| anyhow!("peer task gone"))?;
        rx.await.context("peer task dropped before answer reply")?
    }

    pub async fn accept_answer(&self, sdp: String) -> Result<()> {
        let (tx, rx) = oneshot::channel();
        self.cmd_tx
            .send(PeerCmd::AcceptAnswer { sdp, reply: tx })
            .map_err(|_| anyhow!("peer task gone"))?;
        rx.await
            .context("peer task dropped before accept_answer reply")?
    }

    pub fn add_remote_candidate(&self, candidate: String) {
        let _ = self.cmd_tx.send(PeerCmd::AddRemoteCandidate { candidate });
    }

    pub fn write_frame(&self, frame: EncodedFrame) {
        let _ = self.cmd_tx.send(PeerCmd::WriteFrame(frame));
    }

    pub fn request_keyframe(&self, mid: Mid) {
        let _ = self.cmd_tx.send(PeerCmd::RequestKeyframe { mid });
    }

    pub fn set_bwe_bitrates(&self, minimum: u64, desired: u64) {
        let _ = self
            .cmd_tx
            .send(PeerCmd::SetBweBitrates { minimum, desired });
    }

    pub async fn negotiated_pt(&self, mid: Mid, codec: Codec) -> Option<Pt> {
        let (tx, rx) = oneshot::channel();
        self.cmd_tx
            .send(PeerCmd::NegotiatedPt {
                mid,
                codec,
                reply: tx,
            })
            .ok()?;
        rx.await.ok().flatten()
    }

    pub fn shutdown(&self) {
        let _ = self.cmd_tx.send(PeerCmd::Shutdown);
    }
}

/// Linux defaults UDP socket buffers to ~208 KiB, which can drop high-bitrate
/// video keyframes during scheduling jitter. Asking for 2 MiB eliminates burst
/// drops without exceeding `net.core.rmem_max`.
#[cfg(target_os = "linux")]
fn tune_udp_socket(socket: &UdpSocket) {
    use std::os::fd::AsRawFd as _;
    let fd = socket.as_raw_fd();
    let size: libc::c_int = 2 * 1024 * 1024;
    let len = std::mem::size_of::<libc::c_int>() as libc::socklen_t;
    // SAFETY: `fd` is a valid open UDP socket and `size` is a valid c_int.
    unsafe {
        libc::setsockopt(
            fd,
            libc::SOL_SOCKET,
            libc::SO_RCVBUF,
            (&raw const size).cast(),
            len,
        );
        libc::setsockopt(
            fd,
            libc::SOL_SOCKET,
            libc::SO_SNDBUF,
            (&raw const size).cast(),
            len,
        );
    }
}

#[cfg(not(target_os = "linux"))]
fn tune_udp_socket(_socket: &UdpSocket) {}

async fn drain_outputs(
    rtc: &mut Rtc,
    socket: &UdpSocket,
    event_tx: &mpsc::UnboundedSender<PeerEvent>,
) -> Result<Instant> {
    loop {
        match rtc.poll_output()? {
            Output::Timeout(t) => return Ok(t),
            Output::Transmit(tx) => {
                if let Err(err) = socket.try_send_to(&tx.contents, tx.destination)
                    && err.kind() == std::io::ErrorKind::WouldBlock
                {
                    let _ = socket.send_to(&tx.contents, tx.destination).await;
                }
            }
            Output::Event(ev) => match ev {
                Event::Connected => {
                    let _ = event_tx.send(PeerEvent::Connected);
                }
                Event::MediaAdded(added) => {
                    let (stream_id, track_id) = rtc
                        .media(added.mid)
                        .map(|media| (media.stream_id().to_owned(), media.track_id().to_owned()))
                        .unwrap_or_default();
                    let _ = event_tx.send(PeerEvent::MediaAdded(AddedMediaInfo {
                        mid: added.mid,
                        kind: added.kind,
                        stream_id,
                        track_id,
                    }));
                }
                Event::MediaChanged(changed) => {
                    let event = match rtc.media(changed.mid) {
                        Some(media) if changed.direction.is_receiving() => {
                            PeerEvent::MediaResumed(AddedMediaInfo {
                                mid: changed.mid,
                                kind: media.kind(),
                                stream_id: media.stream_id().to_owned(),
                                track_id: media.track_id().to_owned(),
                            })
                        }
                        _ => PeerEvent::MediaPaused { mid: changed.mid },
                    };
                    let _ = event_tx.send(event);
                }
                Event::MediaData(data) => {
                    let _ = event_tx.send(PeerEvent::MediaData(Box::new(data)));
                }
                Event::KeyframeRequest(req) => {
                    let _ = event_tx.send(PeerEvent::KeyframeRequest { mid: req.mid });
                }
                Event::EgressBitrateEstimate(BweKind::Twcc { estimate, .. })
                | Event::EgressBitrateEstimate(BweKind::Remb { estimate, .. }) => {
                    let _ = event_tx.send(PeerEvent::BweEstimate(estimate.as_u64()));
                }
                Event::MediaIngressStats(s) => {
                    let _ = event_tx.send(PeerEvent::IngressStats(s));
                }
                Event::PeerStats(s) => {
                    let _ = event_tx.send(PeerEvent::PeerStats(s));
                }
                _ => {}
            },
        }
    }
}

/// Returns `false` when the peer loop should shut down.
fn handle_cmd(
    role: PeerRole,
    rtc: &mut Rtc,
    pending_offer: &mut Option<SdpPendingOffer>,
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
                    rtc.sdp_api()
                        .accept_offer(offer)
                        .map(|ans| ans.to_sdp_string())
                        .map_err(|e| anyhow!("accept_offer: {e}"))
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
        PeerCmd::WriteFrame(frame) => {
            if let Some(writer) = rtc.writer(frame.mid)
                && let Err(e) = writer.write(frame.pt, frame.wallclock, frame.rtp_time, frame.data)
            {
                eprintln!("voice: str0m {role:?} write error: {e}");
            }
        }
        PeerCmd::RequestKeyframe { mid } => {
            if let Some(mut writer) = rtc.writer(mid) {
                let _ = writer.request_keyframe(None, KeyframeRequestKind::Pli);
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
    socket: &UdpSocket,
    event_tx: &mpsc::UnboundedSender<PeerEvent>,
) -> Option<Instant> {
    match drain_outputs(rtc, socket, event_tx).await {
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
    socket: UdpSocket,
    local_addr: SocketAddr,
    mut cmd_rx: mpsc::UnboundedReceiver<PeerCmd>,
    event_tx: mpsc::UnboundedSender<PeerEvent>,
) {
    let mut pending_offer: Option<SdpPendingOffer> = None;
    let mut buf = vec![0u8; 65_536];

    let Some(mut next_timeout) = step_peer(role, &mut rtc, &socket, &event_tx).await else {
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
            let Some(t) = step_peer(role, &mut rtc, &socket, &event_tx).await else {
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
            biased;
            recv = socket.recv_from(&mut buf) => {
                let Ok((mut n, mut source)) = recv else {
                    if let Err(e) = recv {
                        eprintln!("voice: str0m {role:?} socket recv error: {e}");
                    }
                    return;
                };
                // Drain a burst of queued UDP packets without bouncing
                // through tokio::select! on every single RTP packet.
                for i in 0..64 {
                    if i > 0 {
                        match socket.try_recv_from(&mut buf) {
                            Ok(next) => (n, source) = next,
                            Err(err) if err.kind() == std::io::ErrorKind::WouldBlock => break,
                            Err(e) => {
                                eprintln!("voice: str0m {role:?} socket recv error: {e}");
                                return;
                            }
                        }
                    }
                    let now = Instant::now();
                    if let Ok(receive) =
                        Receive::new(Protocol::Udp, source, local_addr, &buf[..n])
                        && let Err(e) = rtc.handle_input(Input::Receive(now, receive))
                    {
                        eprintln!("voice: str0m {role:?} handle_input error: {e}");
                    }
                    let Some(t) = step_peer(role, &mut rtc, &socket, &event_tx).await else {
                        return;
                    };
                    next_timeout = t;
                }
            }
            cmd = cmd_rx.recv() => {
                let Some(mut next) = cmd else {
                    return;
                };
                for _ in 0..16 {
                    if !handle_cmd(role, &mut rtc, &mut pending_offer, next) {
                        return;
                    }
                    let Some(t) = step_peer(role, &mut rtc, &socket, &event_tx).await else {
                        return;
                    };
                    next_timeout = t;
                    match cmd_rx.try_recv() {
                        Ok(more) => next = more,
                        Err(_) => break,
                    }
                }
            }
            _ = &mut sleep => {
                if let Err(e) = rtc.handle_input(Input::Timeout(Instant::now())) {
                    eprintln!("voice: str0m {role:?} timeout error: {e}");
                    return;
                }
                let Some(t) = step_peer(role, &mut rtc, &socket, &event_tx).await else {
                    return;
                };
                next_timeout = t;
            }
        }
    }
}
