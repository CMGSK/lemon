//! Presents the watched stream from its own thread, straight from the decoder,
//! so a busy UI thread never delays or drops a frame.

use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use crate::voice::ParticipantIdentity;
use tokio::sync::{Notify, watch};

use super::renderer::{Renderer, Target};
use crate::runtime::RUNTIME;
use crate::voice::Frame;

pub struct Presenter {
    control: Arc<Control>,
    thread: Option<JoinHandle<()>>,
}

#[derive(Default)]
struct Control {
    state: Mutex<State>,
    wake: Notify,
}

#[derive(Default, Clone, Copy)]
struct State {
    /// The surface's size on screen, in device pixels.
    size: (u32, u32),
    /// The surface moved: present the current frame again, so the new
    /// position lands with a commit of the surface itself.
    moved: bool,
    closed: bool,
}

impl Presenter {
    pub fn spawn(
        target: Target,
        frames: watch::Receiver<Option<Frame>>,
        streamer: ParticipantIdentity,
    ) -> Self {
        let control = Arc::new(Control::default());
        let thread = std::thread::Builder::new()
            .name("stream-surface".into())
            .spawn({
                let control = control.clone();
                move || match Renderer::new(target) {
                    Ok(renderer) => RUNTIME.block_on(present(renderer, frames, streamer, &control)),
                    Err(error) => tracing::warn!("stream surface: no renderer: {error:#}"),
                }
            })
            .expect("spawn the stream surface thread");
        Self {
            control,
            thread: Some(thread),
        }
    }

    pub fn resize(&self, size: (u32, u32)) {
        let changed = {
            let mut state = self.control.state.lock().unwrap();
            if state.size == size {
                false
            } else {
                state.size = size;
                true
            }
        };
        if changed {
            self.control.wake.notify_one();
        }
    }

    /// Presents the current frame again after the surface moved. Compositors
    /// may apply a desynchronized subsurface's new position only with its own
    /// next commit, which a still stream would not send for a long time.
    pub fn moved(&self) {
        self.update(|state| state.moved = true);
    }

    fn update(&self, change: impl FnOnce(&mut State)) {
        change(&mut self.control.state.lock().unwrap());
        self.control.wake.notify_one();
    }
}

impl Drop for Presenter {
    /// Waits for the thread, so the renderer lets go of the native surface
    /// before it is destroyed.
    fn drop(&mut self) {
        self.update(|state| state.closed = true);
        if let Some(thread) = self.thread.take() {
            thread.join().ok();
        }
    }
}

async fn present(
    mut renderer: Renderer,
    mut frames: watch::Receiver<Option<Frame>>,
    streamer: ParticipantIdentity,
    control: &Control,
) {
    let mut pacing = std::env::var_os("LEMON_STREAM_PACING")
        .is_some()
        .then(Pacing::default);
    let mut pacer = PlayoutPacer::new();

    // Frame waiting for its smoothed playout instant (only non-zero during
    // burst arrivals so NACK bursts collapse inside `Gate` instead of fast-forwarding).
    let mut pending_draw: Option<(Frame, Instant)> = None;

    let draw_sleep = tokio::time::sleep(Duration::ZERO);
    tokio::pin!(draw_sleep);

    let mut source = None;
    let mut schedule_frame =
        |frame: Option<Frame>,
         pacer: &mut PlayoutPacer,
         pending_draw: &mut Option<(Frame, Instant)>,
         draw_sleep: &mut std::pin::Pin<&mut tokio::time::Sleep>| {
            let Some(frame) = frame.filter(|frame| frame.streamer == streamer) else {
                *pending_draw = None;
                return;
            };
            if source.replace(frame.source_id()) != Some(frame.source_id()) {
                *pacer = PlayoutPacer::new();
            }
            let due = pacer.schedule(frame.planes.pts_ns(), Instant::now());
            draw_sleep
                .as_mut()
                .reset(tokio::time::Instant::from_std(due));
            *pending_draw = Some((frame, due));
        };

    let current = frames.borrow_and_update().clone();
    schedule_frame(current, &mut pacer, &mut pending_draw, &mut draw_sleep);

    loop {
        if let Some((_, due)) = &pending_draw
            && *due <= Instant::now()
        {
            let (frame, _) = pending_draw.take().unwrap();
            if !frame.active() {
                continue;
            }
            let started = pacing.is_some().then(Instant::now);
            let uploaded = renderer.show(frame.planes.clone());
            let prepared = pacing.is_some().then(Instant::now);
            renderer.draw();
            let drawn = Instant::now();
            if let (Some(pacing), Some(started), Some(prepared)) = (&mut pacing, started, prepared)
            {
                pacing.record(started, prepared, drawn);
            }
            let (freeze, hold) = pacer.note_shown(frame.planes.pts_ns(), drawn);
            frame.record_pacing(freeze, hold, uploaded);
            // Request the next frame immediately so steady/jittery streams never
            // stall behind a double timer; during NACK bursts `pending_draw` still
            // holds `Gate.ready == false` while spacing the burst frame, collapsing
            // intermediate stale frames cleanly to live.
            frame.request_next();
            continue;
        }

        let has_draw = pending_draw.is_some();

        tokio::select! {
            biased;
            () = control.wake.notified() => {
                let state = {
                    let mut state = control.state.lock().unwrap();
                    let taken = *state;
                    state.moved = false;
                    taken
                };
                if state.closed {
                    return;
                }
                if renderer.resize(state.size) || state.moved {
                    renderer.draw();
                }
            }
            () = &mut draw_sleep, if has_draw => {}
            changed = frames.changed() => {
                if changed.is_err() {
                    return;
                }
                let frame = frames.borrow_and_update().clone();
                schedule_frame(frame, &mut pacer, &mut pending_draw, &mut draw_sleep);
            }
        }
    }
}

/// Smooths receiver-side burst arrivals using the stream's 90 kHz RTP media
/// timestamps without adding latency or capping frame rate on steady/variable-FPS
/// streams:
/// - Normal arrivals present immediately (`0 ms` added delay).
/// - Burst frames arriving faster than real-time (e.g. released together after
///   NACK recovery) are spaced at ~1.18× real-time so `Gate` collapses stale
///   intermediate burst frames straight to live instead of fast-forwarding.
struct PlayoutPacer {
    /// Last actually presented `(wall, pts_ns)`.
    last_shown: Option<(Instant, u64)>,
    /// Smoothed stream frame interval (e.g. ~16.67 ms at 60 fps, ~33.3 ms at 30 fps).
    frame_period: Duration,
    /// Exponentially smoothed burst hold time reported as jitter buffer in stats.
    hold_ema: Duration,
    /// Candidate freeze held for one frame so a 1-frame DPB flush after a static
    /// window/screen pause is not miscounted as a network freeze.
    pending_freeze: Option<Duration>,
}

const MAX_HOLD: Duration = Duration::from_millis(35);
const MIN_PERIOD: Duration = Duration::from_millis(8);
const MAX_PERIOD: Duration = Duration::from_millis(40);

impl PlayoutPacer {
    fn new() -> Self {
        Self {
            last_shown: None,
            frame_period: Duration::from_micros(16_667),
            hold_ema: Duration::ZERO,
            pending_freeze: None,
        }
    }

    /// Returns when a frame arriving at `now` with `pts_ns` should be drawn.
    fn schedule(&mut self, pts_ns: Option<u64>, now: Instant) -> Instant {
        let Some(pts) = pts_ns else {
            return now;
        };

        if self.last_shown.is_some_and(|(_, prev)| pts < prev) {
            *self = Self::new();
        }

        // Never play burst frames faster than ~1.18x real-time relative to the
        // previous shown frame's media timestamp. Normal/late arrivals have
        // `now >= min_wall` and present immediately with 0 ms added latency.
        let min_wall = match self.last_shown {
            Some((last_wall, last_pts)) if pts > last_pts => {
                let media_dt = Duration::from_nanos(pts - last_pts);
                if media_dt <= Duration::from_millis(50) {
                    last_wall + media_dt.mul_f64(0.85)
                } else {
                    now
                }
            }
            _ => now,
        };

        let due = min_wall.min(now + MAX_HOLD).max(now);
        let hold = due.saturating_duration_since(now);
        self.hold_ema = self.hold_ema.mul_f64(0.90) + hold.mul_f64(0.10);
        due
    }

    /// Records that a frame was drawn at `shown_at` and returns any confirmed
    /// freeze duration (`>= 150 ms` stall during active motion) plus the smoothed
    /// playout hold for stats.
    fn note_shown(
        &mut self,
        pts_ns: Option<u64>,
        shown_at: Instant,
    ) -> (Option<Duration>, Duration) {
        let mut confirmed_freeze = None;
        if let Some(pts) = pts_ns {
            if let Some((prev_wall, prev_pts)) = self.last_shown
                && pts > prev_pts
            {
                let dt = Duration::from_nanos(pts - prev_pts);
                let wall_gap = shown_at.saturating_duration_since(prev_wall);

                // Resolve any candidate freeze from the previous frame: if the
                // immediately following frame jumped in media time by at least half
                // the stall, the previous frame was just flushed out of a 1-frame
                // decoder DPB after a legitimate static-screen pause.
                if let Some(candidate) = self.pending_freeze.take()
                    && dt < candidate / 2
                {
                    confirmed_freeze = Some(candidate);
                }

                let freeze_threshold = Duration::from_millis(150).max(self.frame_period * 3);
                if wall_gap >= freeze_threshold && dt < Duration::from_millis(150) {
                    self.pending_freeze = Some(wall_gap);
                }

                if dt >= Duration::from_millis(6) && dt <= Duration::from_millis(45) {
                    let blended = self.frame_period.mul_f64(0.85) + dt.mul_f64(0.15);
                    self.frame_period = blended.clamp(MIN_PERIOD, MAX_PERIOD);
                }
            }
            self.last_shown = Some((shown_at, pts));
        }
        (confirmed_freeze, self.hold_ema)
    }
}

/// Prototype instrument: logs presented frames once a second, with the time
/// spent importing or uploading and presenting them and the longest gap between two.
#[derive(Default)]
struct Pacing {
    window: Option<Instant>,
    last: Option<Instant>,
    frames: u32,
    prepare: Duration,
    draw: Duration,
    worst_gap: Duration,
}

impl Pacing {
    fn record(&mut self, started: Instant, prepared: Instant, drawn: Instant) {
        let window = *self.window.get_or_insert(started);
        if let Some(last) = self.last.replace(drawn) {
            self.worst_gap = self.worst_gap.max(drawn - last);
        }
        self.frames += 1;
        self.prepare += prepared - started;
        self.draw += drawn - prepared;
        let elapsed = drawn - window;
        if elapsed < Duration::from_secs(1) {
            return;
        }
        let per_frame = |total: Duration| total.as_secs_f64() * 1000. / f64::from(self.frames);
        tracing::debug!(
            "stream surface: {:.1} fps, import/upload {:.2} ms, present {:.2} ms, worst gap {:.1} ms",
            f64::from(self.frames) / elapsed.as_secs_f64(),
            per_frame(self.prepare),
            per_frame(self.draw),
            self.worst_gap.as_secs_f64() * 1000.,
        );
        *self = Self {
            last: self.last,
            ..Self::default()
        };
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const FRAME_60: u64 = 16_666_667;
    const FRAME_30: u64 = 33_333_333;

    #[test]
    fn clean_60fps_stream_adds_zero_latency() {
        let mut pacer = PlayoutPacer::new();
        let start = Instant::now();
        for i in 0..30u64 {
            let pts = i * FRAME_60;
            let now = start + Duration::from_nanos(pts);
            let due = pacer.schedule(Some(pts), now);
            assert_eq!(due, now, "frame {i} should present immediately");
            let (freeze, hold) = pacer.note_shown(Some(pts), due);
            assert!(freeze.is_none());
            assert_eq!(hold, Duration::ZERO);
        }
    }

    #[test]
    fn nack_burst_does_not_fast_forward_immediately() {
        let mut pacer = PlayoutPacer::new();
        let start = Instant::now();
        let due0 = pacer.schedule(Some(0), start);
        pacer.note_shown(Some(0), due0);

        // Stall 60 ms, then frames 1 and 2 arrive back-to-back 0.2 ms apart.
        let stall = start + Duration::from_millis(60);
        let due1 = pacer.schedule(Some(FRAME_60), stall);
        assert_eq!(due1, stall, "late frame presents immediately");
        let (freeze1, _) = pacer.note_shown(Some(FRAME_60), due1);
        assert!(freeze1.is_none());

        // Frame 2 arriving 0.2 ms later is held to ~14 ms so Gate collapses further burst frames.
        let due2 = pacer.schedule(Some(2 * FRAME_60), stall + Duration::from_micros(200));
        assert!(
            due2 >= stall + Duration::from_millis(14),
            "burst frame spaced instead of flashing in 0.2 ms: {:?}",
            due2 - stall
        );
    }

    #[test]
    fn freezes_ignore_static_screens_and_dpb_flushes_but_catch_real_stalls() {
        let mut pacer = PlayoutPacer::new();
        let start = Instant::now();
        let due0 = pacer.schedule(Some(0), start);
        pacer.note_shown(Some(0), due0);

        // Direct static screen for 500 ms (media_dt = 500 ms, wall_gap = 500 ms): NOT a freeze.
        let t1 = start + Duration::from_millis(500);
        let due1 = pacer.schedule(Some(500_000_000), t1);
        let (static_freeze, _) = pacer.note_shown(Some(500_000_000), due1);
        assert!(static_freeze.is_none());

        // 1-frame DPB flush after a 400 ms static window pause:
        // frame N (pts +33 ms) pops out 400 ms later when frame N+1 (pts +433 ms) arrives.
        let t2 = t1 + Duration::from_millis(400);
        let due2 = pacer.schedule(Some(500_000_000 + FRAME_30), t2);
        let (dpb_cand, _) = pacer.note_shown(Some(500_000_000 + FRAME_30), due2);
        assert!(dpb_cand.is_none());
        let t3 = t2 + Duration::from_millis(1);
        let due3 = pacer.schedule(Some(500_000_000 + FRAME_30 + 400_000_000), t3);
        let (dpb_confirmed, _) = pacer.note_shown(Some(500_000_000 + FRAME_30 + 400_000_000), due3);
        assert!(
            dpb_confirmed.is_none(),
            "1-frame DPB flush after static pause must not count as freeze"
        );

        // Real 250 ms network stall during active 30 fps motion: next frame also advances 33 ms.
        let base_pts = 500_000_000 + FRAME_30 + 400_000_000;
        let t4 = t3 + Duration::from_millis(250);
        let due4 = pacer.schedule(Some(base_pts + FRAME_30), t4);
        assert!(
            pacer
                .note_shown(Some(base_pts + FRAME_30), due4)
                .0
                .is_none()
        );
        let t5 = due4 + Duration::from_millis(33);
        let due5 = pacer.schedule(Some(base_pts + 2 * FRAME_30), t5);
        let (real_freeze, _) = pacer.note_shown(Some(base_pts + 2 * FRAME_30), due5);
        assert_eq!(real_freeze, Some(Duration::from_millis(250)));
    }
}
