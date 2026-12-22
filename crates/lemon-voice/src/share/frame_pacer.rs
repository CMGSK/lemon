use std::sync::Arc;
use std::sync::atomic::Ordering;
use std::time::{Duration, Instant};

use tokio::sync::watch;
use tokio_util::sync::CancellationToken;

use super::video_worker::Controls;
use lemon_video::{CapturedFrame, VideoResolution};

const SETTLE_FRAMES: u8 = 3;
const IDLE_INTERVAL: Duration = Duration::from_millis(500);

type Frame = Arc<CapturedFrame>;

pub(super) struct FramePacer {
    frames: watch::Receiver<Option<Frame>>,
    size: VideoResolution,
    interval: Duration,
    controls: Arc<Controls>,
    cancel: CancellationToken,
    runtime: tokio::runtime::Handle,
    next_at: Instant,
    last: Option<Frame>,
    settling: u8,
}

impl FramePacer {
    pub(super) fn new(
        frames: watch::Receiver<Option<Frame>>,
        size: VideoResolution,
        fps: u32,
        controls: Arc<Controls>,
        cancel: CancellationToken,
        runtime: tokio::runtime::Handle,
    ) -> Self {
        Self {
            frames,
            size,
            interval: Duration::from_secs_f64(1.0 / f64::from(fps)),
            controls,
            cancel,
            runtime,
            next_at: Instant::now(),
            last: None,
            settling: 0,
        }
    }

    pub(super) fn peek(&self) -> Option<Frame> {
        self.frames.borrow().clone()
    }

    pub(super) fn next(&mut self) -> Option<(Frame, Instant)> {
        loop {
            std::thread::sleep(self.next_at.saturating_duration_since(Instant::now()));
            if self.cancel.is_cancelled() {
                return None;
            }
            let now = Instant::now();
            match self.newest() {
                None => {
                    self.wait(None);
                    self.next_at = Instant::now();
                }
                Some(frame) if !self.fits(&frame) => self.next_at = now + self.interval,
                Some(frame) => return self.pace(frame, now),
            }
        }
    }

    fn pace(&mut self, mut frame: Frame, mut now: Instant) -> Option<(Frame, Instant)> {
        if !self.is_last(&frame) {
            self.settling = SETTLE_FRAMES;
        } else if self.settling > 0 || self.controls.force_keyframe.load(Ordering::Relaxed) {
            self.settling = self.settling.saturating_sub(1);
        } else {
            self.wait(Some(now + IDLE_INTERVAL));
            if self.cancel.is_cancelled() {
                return None;
            }
            now = Instant::now();
            self.next_at = now;
            if let Some(fresh) = self.newest().filter(|fresh| self.fits(fresh)) {
                if !self.is_last(&fresh) {
                    self.settling = SETTLE_FRAMES;
                }
                frame = fresh;
            }
        }
        self.last = Some(frame.clone());
        self.next_at = if now.saturating_duration_since(self.next_at) > self.interval * 2 {
            now + self.interval
        } else {
            self.next_at + self.interval
        };
        Some((frame, now))
    }

    fn newest(&mut self) -> Option<Frame> {
        self.frames.borrow_and_update().clone()
    }

    fn fits(&self, frame: &CapturedFrame) -> bool {
        (frame.width, frame.height) == (self.size.width, self.size.height)
    }

    fn is_last(&self, frame: &Frame) -> bool {
        self.last
            .as_ref()
            .is_some_and(|last| Arc::ptr_eq(last, frame))
    }

    fn wait(&mut self, until: Option<Instant>) {
        let timeout = async {
            match until {
                Some(until) => tokio::time::sleep_until(until.into()).await,
                None => std::future::pending().await,
            }
        };
        self.runtime.block_on(async {
            tokio::select! {
                _ = self.cancel.cancelled() => {}
                _ = self.frames.changed() => {}
                _ = self.controls.wake.notified() => {}
                _ = timeout => {}
            }
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use lemon_video::FrameData;

    const SIZE: VideoResolution = VideoResolution {
        width: 2,
        height: 2,
    };

    fn frame(width: u32) -> Option<Frame> {
        Some(Arc::new(CapturedFrame {
            width,
            height: 2,
            data: FrameData::Cpu(Default::default()),
        }))
    }

    struct Rig {
        pacer: FramePacer,
        frames: watch::Sender<Option<Frame>>,
        controls: Arc<Controls>,
        cancel: CancellationToken,
        _runtime: tokio::runtime::Runtime,
    }

    fn rig(first: Option<Frame>) -> Rig {
        let runtime = tokio::runtime::Builder::new_multi_thread()
            .worker_threads(1)
            .enable_time()
            .build()
            .unwrap();
        let (frames, receiver) = watch::channel(first);
        let controls = Arc::new(Controls::new(1_000));
        controls.force_keyframe.store(false, Ordering::Relaxed);
        let cancel = CancellationToken::new();
        Rig {
            pacer: FramePacer::new(
                receiver,
                SIZE,
                1_000,
                controls.clone(),
                cancel.clone(),
                runtime.handle().clone(),
            ),
            frames,
            controls,
            cancel,
            _runtime: runtime,
        }
    }

    fn time(pacer: &mut FramePacer) -> Duration {
        let started = Instant::now();
        pacer.next().unwrap();
        started.elapsed()
    }

    #[test]
    fn a_still_picture_settles_and_then_repeats_slowly() {
        let mut rig = rig(frame(2));
        for _ in 0..=SETTLE_FRAMES {
            assert!(time(&mut rig.pacer) < IDLE_INTERVAL / 2);
        }
        assert!(time(&mut rig.pacer) >= IDLE_INTERVAL);
    }

    #[test]
    fn a_requested_keyframe_does_not_wait_for_the_idle_interval() {
        let mut rig = rig(frame(2));
        for _ in 0..=SETTLE_FRAMES {
            rig.pacer.next().unwrap();
        }
        rig.controls.force_keyframe.store(true, Ordering::Relaxed);
        rig.controls.wake.notify_one();
        assert!(time(&mut rig.pacer) < IDLE_INTERVAL / 2);
    }

    #[test]
    fn a_new_picture_ends_the_idle_wait() {
        let mut rig = rig(frame(2));
        for _ in 0..=SETTLE_FRAMES {
            rig.pacer.next().unwrap();
        }
        let fresh = frame(2);
        rig.frames.send_replace(fresh.clone());
        let (shown, _) = rig.pacer.next().unwrap();
        assert!(Arc::ptr_eq(&shown, &fresh.unwrap()));
    }

    #[test]
    fn frames_of_another_size_are_skipped_until_the_share_ends() {
        let mut rig = rig(frame(4));
        let cancel = rig.cancel.clone();
        let stop = std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(20));
            cancel.cancel();
        });
        assert!(rig.pacer.next().is_none());
        stop.join().unwrap();
    }
}
