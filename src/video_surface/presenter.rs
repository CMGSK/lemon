//! Presents the watched stream from its own thread, straight from the decoder,
//! so a busy UI thread never delays or drops a frame.

use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use livekit::prelude::ParticipantIdentity;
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
                    Err(error) => eprintln!("stream surface: no renderer: {error:#}"),
                }
            })
            .expect("spawn the stream surface thread");
        Self {
            control,
            thread: Some(thread),
        }
    }

    pub fn resize(&self, size: (u32, u32)) {
        self.update(|state| state.size = size);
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
    let mut pacing = Pacing::default();
    let mut show = |renderer: &mut Renderer, frame: Option<Frame>| {
        let Some(frame) = frame.filter(|frame| frame.streamer == streamer) else {
            return;
        };
        let started = Instant::now();
        renderer.show(frame.planes.clone());
        frame.request_next();
        let prepared = Instant::now();
        renderer.draw();
        pacing.record(started, prepared, Instant::now());
    };
    let current = frames.borrow_and_update().clone();
    show(&mut renderer, current);
    loop {
        tokio::select! {
            changed = frames.changed() => {
                if changed.is_err() {
                    return;
                }
                let frame = frames.borrow_and_update().clone();
                show(&mut renderer, frame);
            }
            () = control.wake.notified() => {
                let state = *control.state.lock().unwrap();
                if state.closed {
                    return;
                }
                renderer.resize(state.size);
                renderer.draw();
            }
        }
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
        eprintln!(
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
