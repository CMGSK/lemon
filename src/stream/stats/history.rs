use std::collections::VecDeque;

use lemon_voice::{StreamStats, TrackSid};

pub(super) const HISTORY_LEN: usize = 36;

#[derive(Default)]
pub struct StatsHistory {
    track_sid: Option<TrackSid>,
    pub(crate) fps: VecDeque<f64>,
    pub(crate) received_fps: VecDeque<f64>,
    pub(crate) decoded_fps: VecDeque<f64>,
    pub(crate) bitrate_mbps: VecDeque<f64>,
    pub(crate) decode_ms: VecDeque<f64>,
    pub(crate) jitter_ms: VecDeque<f64>,
}

impl StatsHistory {
    pub fn record(&mut self, stats: Option<&StreamStats>) {
        let Some(stats) = stats else {
            self.clear();
            return;
        };
        if self.track_sid.as_ref() != Some(&stats.track_sid) {
            self.clear();
            self.track_sid = Some(stats.track_sid.clone());
        }
        let Some(video) = stats.video.as_ref() else {
            return;
        };
        if let Some(fps) = video.shown_fps.or(video.decoded_fps) {
            push_sample(&mut self.fps, fps.max(0.));
        }
        if let Some(fps) = video.received_fps {
            push_sample(&mut self.received_fps, fps.max(0.));
        }
        if let Some(fps) = video.decoded_fps {
            push_sample(&mut self.decoded_fps, fps.max(0.));
        }
        if let Some(bps) = video.bitrate {
            push_sample(&mut self.bitrate_mbps, (bps / 1e6).max(0.));
        }
        if let Some(ms) = video.decode_ms {
            push_sample(&mut self.decode_ms, ms.max(0.));
        }
        push_sample(&mut self.jitter_ms, video.jitter_ms.max(0.));
    }

    fn clear(&mut self) {
        self.track_sid = None;
        self.fps.clear();
        self.received_fps.clear();
        self.decoded_fps.clear();
        self.bitrate_mbps.clear();
        self.decode_ms.clear();
        self.jitter_ms.clear();
    }
}

fn push_sample(buf: &mut VecDeque<f64>, value: f64) {
    if buf.len() == HISTORY_LEN {
        buf.pop_front();
    }
    buf.push_back(value);
}

#[cfg(test)]
mod tests {
    use lemon_voice::TrackSid;

    use super::{HISTORY_LEN, StatsHistory};
    use lemon_voice::{StreamStats, VideoStats};

    fn video() -> VideoStats {
        VideoStats {
            codec: Some("H264 High".into()),
            decoder: Some("VA-API (FFmpeg)".into()),
            hardware: Some(true),
            resolution: Some((1920, 1080)),
            received_fps: Some(60.0),
            decoded_fps: Some(59.7),
            shown_fps: Some(58.0),
            bitrate: Some(4_250_000.0),
            decode_ms: Some(3.5),
            jitter_ms: 8.2,
            packets_lost: 3,
            loss_percent: Some(0.25),
            ..VideoStats::default()
        }
    }

    #[test]
    fn history_caps_samples_and_resets_when_track_changes() {
        let mut history = StatsHistory::default();
        let stats_a = StreamStats {
            track_sid: TrackSid::from("TR_a"),
            video: Some(video()),
            audio: None,
            connection: None,
        };
        for _ in 0..(HISTORY_LEN + 10) {
            history.record(Some(&stats_a));
        }
        assert_eq!(history.fps.len(), HISTORY_LEN);
        assert_eq!(history.received_fps.len(), HISTORY_LEN);
        assert_eq!(history.decoded_fps.len(), HISTORY_LEN);
        assert_eq!(history.bitrate_mbps.len(), HISTORY_LEN);
        assert_eq!(history.decode_ms.len(), HISTORY_LEN);
        assert_eq!(history.jitter_ms.len(), HISTORY_LEN);

        let stats_b = StreamStats {
            track_sid: TrackSid::from("TR_b"),
            video: Some(video()),
            audio: None,
            connection: None,
        };
        history.record(Some(&stats_b));
        assert_eq!(history.fps.len(), 1);
        assert_eq!(history.received_fps.len(), 1);
        assert_eq!(history.decoded_fps.len(), 1);

        history.record(None);
        assert!(history.fps.is_empty());
        assert!(history.received_fps.is_empty());
        assert!(history.decoded_fps.is_empty());
    }
}
