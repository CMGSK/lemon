//! Turns `str0m` RTP/ICE stats + GStreamer decoder counters into the plain
//! numbers shown in the stats for nerds panel.

use std::time::Duration;

use str0m::stats::{MediaIngressStats, PeerStats};

use super::types::TrackSid;

/// Totals counted by the frame forwarder since the stream was watched.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct LocalCounters {
    pub imports: u64,
    pub uploads: u64,
    pub ages: [Option<u64>; 4],
    /// Frames that came out of the decoder into our forwarder.
    pub frames: u64,
    /// Time spent decoding those frames.
    pub decode_time: Duration,
    /// Time spent wrapping/converting those frames to NV12.
    pub convert_time: Duration,
    /// Frames the view showed.
    pub shown: u64,
    /// Decoded frames overwritten before the view showed them.
    pub frames_dropped: u32,
    /// Playback freezes (`>= 150 ms` unexpected display stalls).
    pub freezes: u32,
    /// Total time spent frozen.
    pub freeze_duration: Duration,
    /// Current adaptive receiver playout jitter cushion, when paced.
    pub jitter_buffer_ms: Option<f64>,
    /// Keyframes received.
    pub key_frames: u32,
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
    pub imports_per_sec: Option<f64>,
    pub upload_bytes_per_sec: Option<f64>,
    /// Milliseconds since receipt, submission, decoder output and presentation.
    pub ages: [Option<u64>; 4],
    /// e.g. `AV1` or `H264 High`.
    pub codec: Option<String>,
    pub decoder: Option<String>,
    /// `None` until the decoder is known.
    pub hardware: Option<bool>,
    pub dmabuf: Option<bool>,
    pub resolution: Option<(u32, u32)>,
    /// Frames assembled from the network.
    pub received_fps: Option<f64>,
    pub decoded_fps: Option<f64>,
    /// Frames handed to our forwarder.
    pub output_fps: Option<f64>,
    /// Frames the view showed.
    pub shown_fps: Option<f64>,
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
    /// e.g. `host udp` or `srflx udp`.
    pub local_candidate: Option<String>,
    pub remote_candidate: Option<String>,
    pub relayed: bool,
}

#[derive(Debug, Clone, Default)]
pub struct Snapshot {
    pub video_codec: Option<String>,
    pub decoder: Option<String>,
    pub hardware: Option<bool>,
    pub dmabuf: Option<bool>,
    pub resolution: Option<(u32, u32)>,
    pub video_bytes: u64,
    pub video_frames_received: u64,
    pub video_jitter_ms: f64,
    pub video_loss_percent: Option<f64>,
    pub video_nacks: u32,
    pub video_plis: u32,
    pub video_firs: u32,
    pub audio_bytes: Option<u64>,
    pub audio_jitter_ms: f64,
    pub audio_loss_percent: Option<f64>,
    pub connection: Option<ConnectionStats>,
    pub local: LocalCounters,
}

impl Snapshot {
    pub fn apply_video_ingress(&mut self, stats: &MediaIngressStats) {
        self.video_bytes = stats.bytes;
        self.video_jitter_ms = f64::from(stats.jitter) / 90.0;
        self.video_loss_percent = stats.loss.map(|l| f64::from(l) * 100.0);
        self.video_nacks = stats.nacks as u32;
        self.video_plis = stats.plis as u32;
        self.video_firs = stats.firs as u32;
    }

    pub fn apply_audio_ingress(&mut self, stats: &MediaIngressStats) {
        self.audio_bytes = Some(stats.bytes);
        self.audio_jitter_ms = f64::from(stats.jitter) / 48.0;
        self.audio_loss_percent = stats.loss.map(|l| f64::from(l) * 100.0);
    }

    pub fn apply_peer_stats(&mut self, peer: &PeerStats, relayed: bool) {
        let pair = peer.selected_candidate_pair.as_ref();
        let rtt_ms = pair
            .and_then(|p| p.current_round_trip_time)
            .or(peer.rtt)
            .map(|d| d.as_secs_f64() * 1000.0);
        let proto = format!(
            "{:?}",
            pair.map(|p| p.protocol)
                .unwrap_or(str0m::net::Protocol::Udp)
        )
        .to_ascii_lowercase();
        let local = pair.map(|p| format!("{} {proto}", p.local.addr));
        let remote = pair.map(|p| format!("{} {proto}", p.remote.addr));
        self.connection = Some(ConnectionStats {
            rtt_ms,
            available_incoming_bitrate: peer.bwe_tx.map(|b| b.as_f64()),
            local_candidate: local,
            remote_candidate: remote,
            relayed,
        });
    }
}

pub fn derive(
    track_sid: TrackSid,
    previous: Option<&Snapshot>,
    current: &Snapshot,
    elapsed: f64,
) -> StreamStats {
    let delta = |prev: Option<f64>, curr: f64| -> Option<f64> {
        let p = prev?;
        (curr >= p).then_some(curr - p)
    };
    let per_sec = |d: Option<f64>| (elapsed > 0.0).then_some(d? / elapsed);
    let ratio = |num: Option<f64>, den: Option<f64>| {
        let d = den.filter(|v| *v > 0.0)?;
        Some(num? / d)
    };

    let d_frames = delta(
        previous.map(|p| p.local.frames as f64),
        current.local.frames as f64,
    );
    let d_rx_frames = delta(
        previous.map(|p| p.video_frames_received as f64),
        current.video_frames_received as f64,
    );
    let d_shown = delta(
        previous.map(|p| p.local.shown as f64),
        current.local.shown as f64,
    );
    let d_vbytes = delta(
        previous.map(|p| p.video_bytes as f64),
        current.video_bytes as f64,
    );

    let video = VideoStats {
        codec: current.video_codec.clone(),
        decoder: current.decoder.clone(),
        hardware: current.hardware,
        dmabuf: current.dmabuf,
        imports_per_sec: per_sec(delta(
            previous.map(|p| p.local.imports as f64),
            current.local.imports as f64,
        )),
        upload_bytes_per_sec: per_sec(delta(
            previous.map(|p| p.local.uploads as f64),
            current.local.uploads as f64,
        )),
        ages: current.local.ages,
        resolution: current.resolution,
        received_fps: per_sec(d_rx_frames),
        decoded_fps: per_sec(d_frames),
        output_fps: per_sec(d_frames),
        shown_fps: per_sec(d_shown),
        bitrate: per_sec(d_vbytes).map(|b| b * 8.0),
        frames_dropped: current.local.frames_dropped,
        freezes: current.local.freezes,
        freeze_duration: current.local.freeze_duration.as_secs_f64(),
        decode_ms: ratio(
            delta(
                previous.map(|p| p.local.decode_time.as_secs_f64()),
                current.local.decode_time.as_secs_f64(),
            ),
            d_frames,
        )
        .map(|s| s * 1000.0),
        convert_ms: ratio(
            delta(
                previous.map(|p| p.local.convert_time.as_secs_f64()),
                current.local.convert_time.as_secs_f64(),
            ),
            d_frames,
        )
        .map(|s| s * 1000.0),
        jitter_ms: current.video_jitter_ms,
        jitter_buffer_ms: current.local.jitter_buffer_ms,
        packets_lost: 0,
        loss_percent: current.video_loss_percent,
        nacks: current.video_nacks,
        plis: current.video_plis,
        firs: current.video_firs,
        key_frames: current.local.key_frames,
    };

    let audio = current.audio_bytes.map(|ab| {
        let d_ab = delta(
            previous.and_then(|p| p.audio_bytes.map(|v| v as f64)),
            ab as f64,
        );
        AudioStats {
            codec: Some("opus".to_owned()),
            bitrate: per_sec(d_ab).map(|b| b * 8.0),
            jitter_ms: current.audio_jitter_ms,
            packets_lost: 0,
            loss_percent: current.audio_loss_percent,
            concealed_percent: None,
        }
    });

    StreamStats {
        track_sid,
        video: Some(video),
        audio,
        connection: current.connection.clone(),
    }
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

#[cfg(test)]
mod tests {
    use super::*;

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
        assert_eq!(
            codec_label("audio/opus", "minptime=10;useinbandfec=1"),
            "opus"
        );
    }

    #[test]
    fn rates_come_from_the_difference_between_polls() {
        let mut before = Snapshot {
            video_codec: Some("AV1".into()),
            decoder: Some("VA-API (vaav1dec)".into()),
            hardware: Some(true),
            resolution: Some((1920, 1080)),
            video_bytes: 1_000_000,
            video_frames_received: 100,
            local: LocalCounters {
                imports: 0,
                uploads: 0,
                ages: [None; 4],
                frames: 100,
                decode_time: Duration::from_millis(200),
                convert_time: Duration::from_millis(10),
                shown: 100,
                frames_dropped: 2,
                freezes: 1,
                freeze_duration: Duration::from_millis(250),
                jitter_buffer_ms: Some(12.5),
                key_frames: 1,
            },
            ..Snapshot::default()
        };
        let mut after = before.clone();
        after.video_bytes = 1_250_000;
        after.video_frames_received = 160;
        after.local.frames = 160;
        after.local.decode_time = Duration::from_millis(500);
        after.local.convert_time = Duration::from_millis(70);
        after.local.shown = 157;
        before.video_jitter_ms = 4.0;
        after.video_jitter_ms = 4.0;

        let stats = derive(TrackSid::from("TR_video"), Some(&before), &after, 1.0);
        let video = stats.video.unwrap();
        assert_eq!(video.decoded_fps, Some(60.0));
        assert_eq!(video.received_fps, Some(60.0));
        assert_eq!(video.shown_fps, Some(57.0));
        assert_eq!(video.bitrate, Some(2_000_000.0));
        assert!((video.decode_ms.unwrap() - 5.0).abs() < 1e-9);
        assert!((video.convert_ms.unwrap() - 1.0).abs() < 1e-9);
    }
}
