//! Turns WebRTC stats reports for the watched screen share into the plain
//! numbers shown in the stats for nerds panel. Rates come from the difference
//! between two snapshots taken about a second apart.

use std::time::{Duration, Instant};

use livekit::prelude::TrackSid;
use livekit::webrtc::stats::{self as rtc, IceCandidateType, RtcStats};

/// What one poll saw: the inbound streams, how the connection looked, and our
/// own counters from turning decoded frames into images.
#[derive(Debug, Clone, Default)]
pub struct Snapshot {
    pub video: Option<Inbound>,
    pub audio: Option<Inbound>,
    pub connection: Option<ConnectionStats>,
    pub local: LocalCounters,
}

#[derive(Debug, Clone, Default)]
pub struct Inbound {
    pub rtp: rtc::InboundRtpStats,
    pub codec: Option<String>,
}

/// Totals counted by the frame forwarder since the stream was watched.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct LocalCounters {
    /// Frames that came out of the decoder into our forwarder.
    pub frames: u64,
    /// Time spent converting those frames to BGRA images.
    pub convert_time: Duration,
}

#[derive(Debug, Clone, PartialEq)]
pub struct StreamStats {
    pub track_sid: TrackSid,
    pub video: Option<VideoStats>,
    pub audio: Option<AudioStats>,
    pub connection: Option<ConnectionStats>,
}

/// Totals are known from the first poll; rates (`Option`s) need two.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct VideoStats {
    /// e.g. `AV1` or `H264 High`.
    pub codec: Option<String>,
    pub decoder: Option<String>,
    /// `None` until the decoder is known.
    pub hardware: Option<bool>,
    pub resolution: Option<(u32, u32)>,
    /// Frames assembled from the network.
    pub received_fps: Option<f64>,
    pub decoded_fps: Option<f64>,
    /// Frames handed to our forwarder.
    pub output_fps: Option<f64>,
    pub bitrate: Option<f64>,
    pub frames_dropped: u32,
    pub freezes: u32,
    pub freeze_duration: f64,
    pub decode_ms: Option<f64>,
    pub convert_ms: Option<f64>,
    pub jitter_ms: f64,
    pub jitter_buffer_ms: Option<f64>,
    pub packets_lost: i64,
    pub loss_percent: Option<f64>,
    pub nacks: u32,
    pub plis: u32,
    pub firs: u32,
    pub key_frames: u32,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct AudioStats {
    pub codec: Option<String>,
    pub bitrate: Option<f64>,
    pub jitter_ms: f64,
    pub packets_lost: i64,
    pub loss_percent: Option<f64>,
    pub concealed_percent: Option<f64>,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct ConnectionStats {
    pub rtt_ms: Option<f64>,
    pub available_incoming_bitrate: Option<f64>,
    /// e.g. `host udp` or `relay udp via tls`.
    pub local_candidate: Option<String>,
    pub remote_candidate: Option<String>,
    pub relayed: bool,
}

impl Snapshot {
    /// `video` and `audio` are the reports of the watched video track and its
    /// screen share audio track.
    pub fn parse(video: &[RtcStats], audio: Option<&[RtcStats]>, local: LocalCounters) -> Self {
        Self {
            video: inbound(video, "video"),
            audio: audio.and_then(|audio| inbound(audio, "audio")),
            connection: connection(video),
            local,
        }
    }
}

fn inbound(report: &[RtcStats], kind: &str) -> Option<Inbound> {
    let rtp = report.iter().find_map(|stats| match stats {
        RtcStats::InboundRtp(rtp) if rtp.stream.kind == kind => Some(rtp),
        _ => None,
    })?;
    let codec = report.iter().find_map(|stats| match stats {
        RtcStats::Codec(codec) if codec.rtc.id == rtp.stream.codec_id => Some(codec_label(
            &codec.codec.mime_type,
            &codec.codec.sdp_fmtp_line,
        )),
        _ => None,
    });
    Some(Inbound {
        rtp: rtp.clone(),
        codec,
    })
}

fn connection(report: &[RtcStats]) -> Option<ConnectionStats> {
    let selected = report.iter().find_map(|stats| match stats {
        RtcStats::Transport(transport) => {
            Some(transport.transport.selected_candidate_pair_id.as_str())
        }
        _ => None,
    });
    let pair = report
        .iter()
        .filter_map(|stats| match stats {
            RtcStats::CandidatePair(pair) => Some(pair),
            _ => None,
        })
        .find(|pair| match selected {
            Some(id) if !id.is_empty() => pair.rtc.id == id,
            _ => {
                pair.candidate_pair.nominated
                    && pair.candidate_pair.state == Some(rtc::IceCandidatePairState::Succeeded)
            }
        })?;
    let pair = &pair.candidate_pair;
    let local = report.iter().find_map(|stats| match stats {
        RtcStats::LocalCandidate(candidate) if candidate.rtc.id == pair.local_candidate_id => {
            Some(&candidate.local_candidate)
        }
        _ => None,
    });
    let remote = report.iter().find_map(|stats| match stats {
        RtcStats::RemoteCandidate(candidate) if candidate.rtc.id == pair.remote_candidate_id => {
            Some(&candidate.remote_candidate)
        }
        _ => None,
    });
    let is_relay = |candidate: Option<&rtc::dictionaries::IceCandidateStats>| {
        candidate.is_some_and(|candidate| candidate.candidate_type == Some(IceCandidateType::Relay))
    };
    Some(ConnectionStats {
        rtt_ms: positive(pair.current_round_trip_time).map(|rtt| rtt * 1000.0),
        available_incoming_bitrate: positive(pair.available_incoming_bitrate),
        local_candidate: local.map(candidate_label),
        remote_candidate: remote.map(candidate_label),
        relayed: is_relay(local) || is_relay(remote),
    })
}

fn candidate_label(candidate: &rtc::dictionaries::IceCandidateStats) -> String {
    let kind = match candidate.candidate_type {
        Some(IceCandidateType::Host) => "host",
        Some(IceCandidateType::Srflx) => "srflx",
        Some(IceCandidateType::Prflx) => "prflx",
        Some(IceCandidateType::Relay) => "relay",
        None => "?",
    };
    let mut label = format!("{kind} {}", candidate.protocol);
    if let Some(relay) = candidate.relay_protocol {
        let relay = match relay {
            rtc::IceServerTransportProtocol::Udp => "udp",
            rtc::IceServerTransportProtocol::Tcp => "tcp",
            rtc::IceServerTransportProtocol::Tls => "tls",
        };
        label.push_str(" via ");
        label.push_str(relay);
    }
    label
}

/// `video/H264` with `profile-level-id=64001f` becomes `H264 High`.
pub fn codec_label(mime_type: &str, fmtp: &str) -> String {
    let name = mime_type
        .split_once('/')
        .map_or(mime_type, |(_, name)| name);
    let param = |key: &str| {
        fmtp.split(';')
            .filter_map(|pair| pair.trim().split_once('='))
            .find(|(name, _)| name.eq_ignore_ascii_case(key))
            .map(|(_, value)| value.trim())
    };
    let profile = match name.to_ascii_uppercase().as_str() {
        "H264" => param("profile-level-id")
            .and_then(h264_profile)
            .map(str::to_owned),
        "VP9" => param("profile-id").map(|id| format!("profile {id}")),
        "AV1" => param("profile").and_then(|profile| match profile {
            "0" => Some("Main".to_owned()),
            "1" => Some("High".to_owned()),
            "2" => Some("Professional".to_owned()),
            _ => None,
        }),
        _ => None,
    };
    match profile {
        Some(profile) => format!("{name} {profile}"),
        None => name.to_owned(),
    }
}

fn h264_profile(profile_level_id: &str) -> Option<&'static str> {
    let idc = u8::from_str_radix(profile_level_id.get(0..2)?, 16).ok()?;
    let iop = u8::from_str_radix(profile_level_id.get(2..4)?, 16).ok()?;
    Some(match idc {
        0x42 if iop & 0x40 != 0 => "Constrained Baseline",
        0x42 => "Baseline",
        0x4d => "Main",
        0x58 => "Extended",
        0x64 if iop & 0x0c == 0x0c => "Constrained High",
        0x64 => "High",
        0xf4 => "High 4:4:4",
        _ => return None,
    })
}

fn positive(value: f64) -> Option<f64> {
    (value > 0.0).then_some(value)
}

/// How much a counter grew between two polls; `None` without a previous poll
/// or when the counter went back, as it does when the stream restarts.
fn delta(previous: Option<f64>, current: f64) -> Option<f64> {
    let previous = previous?;
    (current >= previous).then_some(current - previous)
}

fn per_second(delta: Option<f64>, elapsed: f64) -> Option<f64> {
    (elapsed > 0.0).then_some(delta? / elapsed)
}

fn ratio(numerator: Option<f64>, denominator: Option<f64>) -> Option<f64> {
    let denominator = denominator.filter(|denominator| *denominator > 0.0)?;
    Some(numerator? / denominator)
}

fn loss_percent(
    previous: Option<&rtc::InboundRtpStats>,
    current: &rtc::InboundRtpStats,
) -> Option<f64> {
    let lost = delta(
        previous.map(|p| p.received.packets_lost.max(0) as f64),
        current.received.packets_lost.max(0) as f64,
    )?;
    let received = delta(
        previous.map(|p| p.received.packets_received as f64),
        current.received.packets_received as f64,
    )?;
    ratio(Some(lost * 100.0), Some(lost + received))
}

fn bitrate(
    previous: Option<&rtc::InboundRtpStats>,
    current: &rtc::InboundRtpStats,
    elapsed: f64,
) -> Option<f64> {
    per_second(
        delta(
            previous.map(|p| p.inbound.bytes_received as f64),
            current.inbound.bytes_received as f64,
        ),
        elapsed,
    )
    .map(|bytes| bytes * 8.0)
}

/// `elapsed` is the time in seconds between `previous` and `current`.
pub fn derive(
    track_sid: TrackSid,
    previous: Option<&Snapshot>,
    current: &Snapshot,
    elapsed: f64,
) -> StreamStats {
    let video = current.video.as_ref().map(|video| {
        let previous_video = previous
            .and_then(|previous| previous.video.as_ref())
            .map(|previous| &previous.rtp);
        derive_video(
            video,
            previous_video,
            previous.map(|previous| previous.local),
            current.local,
            elapsed,
        )
    });
    let audio = current.audio.as_ref().map(|audio| {
        let previous = previous
            .and_then(|previous| previous.audio.as_ref())
            .map(|previous| &previous.rtp);
        derive_audio(audio, previous, elapsed)
    });
    StreamStats {
        track_sid,
        video,
        audio,
        connection: current.connection.clone(),
    }
}

fn derive_video(
    video: &Inbound,
    previous: Option<&rtc::InboundRtpStats>,
    previous_local: Option<LocalCounters>,
    local: LocalCounters,
    elapsed: f64,
) -> VideoStats {
    let rtp = &video.rtp;
    let inbound = &rtp.inbound;
    let was = |field: fn(&rtc::InboundRtpStats) -> f64| previous.map(field);
    let decoded = delta(
        was(|p| p.inbound.frames_decoded.into()),
        inbound.frames_decoded.into(),
    );
    let local_frames = delta(previous_local.map(|p| p.frames as f64), local.frames as f64);
    let decoder = (!inbound.decoder_implementation.is_empty())
        .then(|| inbound.decoder_implementation.clone());
    let hardware = decoder
        .as_ref()
        .map(|decoder| inbound.power_efficient_decoder || decoder.contains("VA-API"));
    VideoStats {
        codec: video.codec.clone(),
        decoder,
        hardware,
        resolution: (inbound.frame_width > 0 && inbound.frame_height > 0)
            .then_some((inbound.frame_width, inbound.frame_height)),
        received_fps: per_second(
            delta(
                was(|p| p.inbound.frames_received as f64),
                inbound.frames_received as f64,
            ),
            elapsed,
        ),
        decoded_fps: per_second(decoded, elapsed),
        output_fps: per_second(local_frames, elapsed),
        bitrate: bitrate(previous, rtp, elapsed),
        frames_dropped: inbound.frames_dropped,
        freezes: inbound.freeze_count,
        freeze_duration: inbound.total_freeze_duration,
        decode_ms: ratio(
            delta(
                was(|p| p.inbound.total_decode_time),
                inbound.total_decode_time,
            ),
            decoded,
        )
        .map(|seconds| seconds * 1000.0),
        convert_ms: ratio(
            delta(
                previous_local.map(|p| p.convert_time.as_secs_f64()),
                local.convert_time.as_secs_f64(),
            ),
            local_frames,
        )
        .map(|seconds| seconds * 1000.0),
        jitter_ms: rtp.received.jitter * 1000.0,
        jitter_buffer_ms: jitter_buffer_ms(previous, rtp),
        packets_lost: rtp.received.packets_lost,
        loss_percent: loss_percent(previous, rtp),
        nacks: inbound.nack_count,
        plis: inbound.pli_count,
        firs: inbound.fir_count,
        key_frames: inbound.key_frames_decoded,
    }
}

fn jitter_buffer_ms(
    previous: Option<&rtc::InboundRtpStats>,
    current: &rtc::InboundRtpStats,
) -> Option<f64> {
    ratio(
        delta(
            previous.map(|p| p.inbound.jitter_buffer_delay),
            current.inbound.jitter_buffer_delay,
        ),
        delta(
            previous.map(|p| p.inbound.jitter_buffer_emitted_count as f64),
            current.inbound.jitter_buffer_emitted_count as f64,
        ),
    )
    .map(|seconds| seconds * 1000.0)
}

fn derive_audio(
    audio: &Inbound,
    previous: Option<&rtc::InboundRtpStats>,
    elapsed: f64,
) -> AudioStats {
    let rtp = &audio.rtp;
    AudioStats {
        codec: audio.codec.clone(),
        bitrate: bitrate(previous, rtp, elapsed),
        jitter_ms: rtp.received.jitter * 1000.0,
        packets_lost: rtp.received.packets_lost,
        loss_percent: loss_percent(previous, rtp),
        concealed_percent: ratio(
            delta(
                previous.map(|p| p.inbound.concealed_samples as f64),
                rtp.inbound.concealed_samples as f64,
            )
            .map(|samples| samples * 100.0),
            delta(
                previous.map(|p| p.inbound.total_samples_received as f64),
                rtp.inbound.total_samples_received as f64,
            ),
        ),
    }
}

/// Counts the frames that reach the UI, which can be fewer than the decoder
/// produces when the UI falls behind.
#[derive(Default)]
pub struct ShownRate {
    frames: u64,
    mark: Option<(Instant, u64)>,
    fps: Option<f64>,
}

impl ShownRate {
    pub fn count(&mut self) {
        self.frames += 1;
    }

    /// Updates the rate from the frames shown since the last sample.
    pub fn sample(&mut self, now: Instant) {
        if let Some((at, frames)) = self.mark {
            let elapsed = now.duration_since(at).as_secs_f64();
            if elapsed > 0.0 {
                self.fps = Some((self.frames - frames) as f64 / elapsed);
            }
        }
        self.mark = Some((now, self.frames));
    }

    pub fn fps(&self) -> Option<f64> {
        self.fps
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sid() -> TrackSid {
        TrackSid::try_from("TR_video".to_owned()).unwrap()
    }

    fn video(frames: u32, bytes: u64, decode_time: f64, lost: i64, received: u64) -> Inbound {
        let mut rtp = rtc::InboundRtpStats::default();
        rtp.stream.kind = "video".into();
        rtp.inbound.frames_decoded = frames;
        rtp.inbound.frames_received = frames as u64;
        rtp.inbound.bytes_received = bytes;
        rtp.inbound.total_decode_time = decode_time;
        rtp.inbound.jitter_buffer_delay = frames as f64 * 0.02;
        rtp.inbound.jitter_buffer_emitted_count = frames as u64;
        rtp.inbound.frame_width = 1920;
        rtp.inbound.frame_height = 1080;
        rtp.inbound.decoder_implementation = "VA-API (FFmpeg)".into();
        rtp.inbound.power_efficient_decoder = true;
        rtp.received.packets_lost = lost;
        rtp.received.packets_received = received;
        rtp.received.jitter = 0.004;
        Inbound {
            rtp,
            codec: Some("AV1".into()),
        }
    }

    fn snapshot(video: Inbound, local_frames: u64, convert_ms: u64) -> Snapshot {
        Snapshot {
            video: Some(video),
            local: LocalCounters {
                frames: local_frames,
                convert_time: Duration::from_millis(convert_ms),
            },
            ..Snapshot::default()
        }
    }

    #[test]
    fn rates_come_from_the_difference_between_polls() {
        let before = snapshot(video(100, 1_000_000, 0.5, 2, 1000), 100, 200);
        let after = snapshot(video(160, 1_250_000, 0.8, 7, 1495), 158, 316);
        let video = derive(sid(), Some(&before), &after, 1.0).video.unwrap();
        assert_eq!(video.decoded_fps, Some(60.0));
        assert_eq!(video.received_fps, Some(60.0));
        assert_eq!(video.output_fps, Some(58.0));
        assert_eq!(video.bitrate, Some(2_000_000.0));
        assert!((video.decode_ms.unwrap() - 5.0).abs() < 1e-9);
        assert!((video.convert_ms.unwrap() - 2.0).abs() < 1e-9);
        assert!((video.jitter_buffer_ms.unwrap() - 20.0).abs() < 1e-9);
        assert!((video.loss_percent.unwrap() - 1.0).abs() < 1e-9);
        assert_eq!(video.packets_lost, 7);
        assert_eq!(video.jitter_ms, 4.0);
        assert_eq!(video.resolution, Some((1920, 1080)));
        assert_eq!(video.hardware, Some(true));
        assert_eq!(video.codec.as_deref(), Some("AV1"));
    }

    #[test]
    fn rates_are_unknown_after_one_poll() {
        let only = snapshot(video(100, 1_000_000, 0.5, 2, 1000), 100, 200);
        let video = derive(sid(), None, &only, 1.0).video.unwrap();
        assert_eq!(video.decoded_fps, None);
        assert_eq!(video.bitrate, None);
        assert_eq!(video.decode_ms, None);
        assert_eq!(video.loss_percent, None);
        assert_eq!(video.resolution, Some((1920, 1080)));
    }

    #[test]
    fn counters_that_go_back_give_no_rate() {
        let before = snapshot(video(100, 1_000_000, 0.5, 0, 1000), 100, 200);
        let after = snapshot(video(10, 50_000, 0.05, 0, 50), 10, 20);
        let video = derive(sid(), Some(&before), &after, 1.0).video.unwrap();
        assert_eq!(video.decoded_fps, None);
        assert_eq!(video.bitrate, None);
        assert_eq!(video.convert_ms, None);
    }

    #[test]
    fn a_software_decoder_is_not_hardware() {
        let mut stream = video(1, 1, 0.0, 0, 1);
        stream.rtp.inbound.decoder_implementation = "libvpx".into();
        stream.rtp.inbound.power_efficient_decoder = false;
        let video = derive(sid(), None, &snapshot(stream, 0, 0), 1.0)
            .video
            .unwrap();
        assert_eq!(video.hardware, Some(false));
        assert_eq!(video.decoder.as_deref(), Some("libvpx"));
    }

    #[test]
    fn va_api_counts_as_hardware_without_the_power_efficient_flag() {
        let mut stream = video(1, 1, 0.0, 0, 1);
        stream.rtp.inbound.power_efficient_decoder = false;
        let video = derive(sid(), None, &snapshot(stream, 0, 0), 1.0)
            .video
            .unwrap();
        assert_eq!(video.hardware, Some(true));
    }

    #[test]
    fn an_unknown_decoder_is_neither() {
        let mut stream = video(0, 0, 0.0, 0, 0);
        stream.rtp.inbound.decoder_implementation.clear();
        let video = derive(sid(), None, &snapshot(stream, 0, 0), 1.0)
            .video
            .unwrap();
        assert_eq!(video.hardware, None);
        assert_eq!(video.decoder, None);
    }

    #[test]
    fn audio_concealment_is_a_share_of_samples() {
        let audio = |concealed, total, bytes| {
            let mut rtp = rtc::InboundRtpStats::default();
            rtp.stream.kind = "audio".into();
            rtp.inbound.concealed_samples = concealed;
            rtp.inbound.total_samples_received = total;
            rtp.inbound.bytes_received = bytes;
            Snapshot {
                audio: Some(Inbound {
                    rtp,
                    codec: Some("opus".into()),
                }),
                ..Snapshot::default()
            }
        };
        let stats = derive(
            sid(),
            Some(&audio(10, 48_000, 0)),
            &audio(490, 96_000, 16_000),
            1.0,
        );
        let audio = stats.audio.unwrap();
        assert_eq!(audio.concealed_percent, Some(1.0));
        assert_eq!(audio.bitrate, Some(128_000.0));
        assert_eq!(stats.video, None);
    }

    #[test]
    fn codecs_are_named_with_their_profile() {
        assert_eq!(codec_label("video/AV1", ""), "AV1");
        assert_eq!(
            codec_label("video/AV1", "level-idx=5;profile=0;tier=0"),
            "AV1 Main"
        );
        assert_eq!(
            codec_label(
                "video/H264",
                "level-asymmetry-allowed=1;packetization-mode=1;profile-level-id=640c1f"
            ),
            "H264 Constrained High"
        );
        assert_eq!(
            codec_label("video/H264", "profile-level-id=64001f"),
            "H264 High"
        );
        assert_eq!(
            codec_label("video/H264", "profile-level-id=42e01f"),
            "H264 Constrained Baseline"
        );
        assert_eq!(codec_label("video/VP9", "profile-id=2"), "VP9 profile 2");
        assert_eq!(codec_label("video/VP8", ""), "VP8");
        assert_eq!(
            codec_label("audio/opus", "minptime=10;useinbandfec=1"),
            "opus"
        );
    }

    fn pair(id: &str, nominated: bool) -> RtcStats {
        let mut pair = rtc::CandidatePairStats::default();
        pair.rtc.id = id.into();
        pair.candidate_pair.local_candidate_id = format!("{id}-local");
        pair.candidate_pair.remote_candidate_id = format!("{id}-remote");
        pair.candidate_pair.nominated = nominated;
        pair.candidate_pair.state = Some(rtc::IceCandidatePairState::Succeeded);
        pair.candidate_pair.current_round_trip_time = 0.042;
        pair.candidate_pair.available_incoming_bitrate = 5e6;
        RtcStats::CandidatePair(pair)
    }

    #[test]
    fn the_selected_candidate_pair_describes_the_connection() {
        let mut transport = rtc::TransportStats::default();
        transport.transport.selected_candidate_pair_id = "b".into();
        let mut local = rtc::LocalCandidateStats::default();
        local.rtc.id = "b-local".into();
        local.local_candidate.candidate_type = Some(IceCandidateType::Relay);
        local.local_candidate.protocol = "udp".into();
        local.local_candidate.relay_protocol = Some(rtc::IceServerTransportProtocol::Tls);
        let mut remote = rtc::RemoteCandidateStats::default();
        remote.rtc.id = "b-remote".into();
        remote.remote_candidate.candidate_type = Some(IceCandidateType::Host);
        remote.remote_candidate.protocol = "udp".into();
        let report = [
            pair("a", true),
            pair("b", false),
            RtcStats::Transport(transport),
            RtcStats::LocalCandidate(local),
            RtcStats::RemoteCandidate(remote),
        ];
        let connection = Snapshot::parse(&report, None, LocalCounters::default())
            .connection
            .unwrap();
        assert_eq!(
            connection.local_candidate.as_deref(),
            Some("relay udp via tls")
        );
        assert_eq!(connection.remote_candidate.as_deref(), Some("host udp"));
        assert!(connection.relayed);
        assert!((connection.rtt_ms.unwrap() - 42.0).abs() < 1e-9);
        assert_eq!(connection.available_incoming_bitrate, Some(5e6));
    }

    #[test]
    fn the_codec_is_found_by_its_id() {
        let mut rtp = rtc::InboundRtpStats::default();
        rtp.stream.kind = "video".into();
        rtp.stream.codec_id = "c2".into();
        let codec = |id: &str, mime: &str| {
            let mut codec = rtc::CodecStats::default();
            codec.rtc.id = id.into();
            codec.codec.mime_type = mime.into();
            RtcStats::Codec(codec)
        };
        let report = [
            codec("c1", "video/VP8"),
            RtcStats::InboundRtp(rtp),
            codec("c2", "video/AV1"),
        ];
        let snapshot = Snapshot::parse(&report, None, LocalCounters::default());
        assert_eq!(snapshot.video.unwrap().codec.as_deref(), Some("AV1"));
        assert!(snapshot.audio.is_none());
        assert!(snapshot.connection.is_none());
    }

    #[test]
    fn the_shown_rate_counts_frames_between_samples() {
        let mut rate = ShownRate::default();
        let start = Instant::now();
        rate.count();
        rate.sample(start);
        assert_eq!(rate.fps(), None);
        for _ in 0..30 {
            rate.count();
        }
        rate.sample(start + Duration::from_millis(500));
        assert_eq!(rate.fps(), Some(60.0));
    }
}
