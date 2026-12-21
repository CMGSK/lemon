//! Loss, keyframe requests and decoder fallback use a single per-viewer clock.
use super::*;
/// How often to ask for a keyframe while the stream has not decoded yet.
const KEYFRAME_RETRY: Duration = Duration::from_secs(1);
/// Minimum interval between PLIs triggered by packet gaps, so brief loss never
/// floods the sender with back-to-back keyframe stalls.
const PLI_COOLDOWN: Duration = Duration::from_millis(500);

// Silence, a hidden view or an idle publisher is not a decoder failure.
// Only count a continuous run of submitted frames without a single output.
#[derive(Default)]
struct DecodeProgress {
    last: Option<Instant>,
    waiting: Option<Instant>,
    frames: u64,
}
impl DecodeProgress {
    fn stalled(&mut self, now: Instant, frames: u64) -> bool {
        if self.frames != frames
            || self
                .last
                .is_none_or(|last| now.duration_since(last) > Duration::from_secs(1))
        {
            self.frames = frames;
            self.waiting = Some(now);
        }
        self.last = Some(now);
        self.waiting
            .is_some_and(|start| now.duration_since(start) >= Duration::from_secs(2))
    }
}

pub(super) struct Recovery {
    waiting: bool,
    last_request: Instant,
    retry_at: Instant,
    software: Option<Codec>,
    progress: DecodeProgress,
    stalled: bool,
}
impl Recovery {
    pub(super) fn new(now: Instant) -> Self {
        Self {
            waiting: false,
            last_request: now - PLI_COOLDOWN,
            retry_at: now,
            software: None,
            progress: Default::default(),
            stalled: false,
        }
    }
    pub(super) fn gap(&mut self) {
        self.waiting = true;
    }
    pub(super) fn request_due(&mut self, now: Instant, decoded: bool, idle: bool) -> bool {
        if !self.waiting && decoded {
            return false;
        }
        let interval = if self.waiting && !idle {
            PLI_COOLDOWN
        } else {
            KEYFRAME_RETRY
        };
        if now.duration_since(self.last_request) < interval {
            return false;
        }
        self.last_request = now;
        true
    }
    pub(super) fn admit(&mut self, now: Instant, keyframe: bool) -> bool {
        if now < self.retry_at || (self.waiting && !keyframe) {
            return false;
        }
        self.waiting = false;
        true
    }
    pub(super) fn failed(&mut self, now: Instant, hardware: Option<Codec>) {
        self.waiting = true;
        if let Some(codec) = hardware {
            self.software = Some(codec);
        } else {
            self.retry_at = now + Duration::from_secs(1);
        }
    }
    pub(super) fn opening(&mut self, codec: Codec) -> bool {
        self.progress = Default::default();
        self.stalled = false;
        self.software == Some(codec)
    }
    pub(super) fn stalled(&self) -> bool {
        self.stalled
    }
    pub(super) fn submitted(&mut self, now: Instant, frames: u64) {
        self.stalled = self.progress.stalled(now, frames);
    }
}

#[test]
fn loss_coalesces_requests_and_software_failure_backs_off() {
    let now = Instant::now();
    let mut state = Recovery::new(now);
    state.gap();
    assert!(state.request_due(now, true, false));
    assert!(!state.admit(now, false));
    state.gap();
    assert!(!state.request_due(now, true, false));
    assert!(!state.request_due(now + PLI_COOLDOWN, true, true));
    assert!(state.request_due(now + PLI_COOLDOWN, true, false));
    assert!(state.admit(now + PLI_COOLDOWN, true));
    state.failed(now + PLI_COOLDOWN, None);
    assert!(!state.admit(now + KEYFRAME_RETRY, true));
    assert!(state.admit(now + PLI_COOLDOWN + KEYFRAME_RETRY, true));
}
#[test]
fn decoder_stall_requires_continuing_input_without_new_output() {
    let mut progress = DecodeProgress::default();
    let t = Instant::now();
    for (s, n, stalled) in [
        (0, 0, false),
        (1, 3, false),
        (10, 3, false),
        (11, 3, false),
        (12, 3, true),
        (13, 4, false),
    ] {
        assert_eq!(progress.stalled(t + Duration::from_secs(s), n), stalled);
    }
}
