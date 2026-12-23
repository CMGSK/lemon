use std::sync::Arc;
use std::time::Duration;

use anyhow::Result;
use futures::channel::mpsc::{self, UnboundedReceiver, UnboundedSender};

#[cfg(test)]
use super::frame::Frame;
use super::frame::FrameSlot;
use super::pipeline::{Options, Pipeline, Signal};
use super::sound::Sound;
use super::state::{Effect, Event, PlayerState, Progress};

/// A clip's state machine and the pipeline it drives, without any UI.
pub struct Player {
    uri: String,
    options: Options,
    state: PlayerState,
    pipeline: Option<Pipeline>,
    frames: Arc<FrameSlot>,
    signals: UnboundedSender<Signal>,
    sound: Sound,
    seeking: Seeking,
    /// Cleared once the GPU scaler refused this clip, so it reopens and
    /// stays on the CPU.
    gpu: bool,
}

/// Seeks run one at a time. A drag asks for many, so only the newest waits
/// behind the one in flight.
#[derive(Default)]
struct Seeking {
    in_flight: bool,
    next: Option<Duration>,
}

impl Player {
    /// The receiver yields what the pipeline reports once it opens.
    pub fn new(uri: String, options: Options, sound: Sound) -> (Self, UnboundedReceiver<Signal>) {
        let (signals, receiver) = mpsc::unbounded();
        let player = Self {
            uri,
            options,
            state: PlayerState::Idle,
            pipeline: None,
            frames: Arc::default(),
            signals,
            sound,
            seeking: Seeking::default(),
            gpu: true,
        };
        (player, receiver)
    }

    pub fn state(&self) -> &PlayerState {
        &self.state
    }

    pub fn sound(&self) -> Sound {
        self.sound
    }

    pub fn handle(&mut self, event: Event) {
        // A seek always drains and refills the network buffer; its own
        // settling says when the data is back.
        if matches!(event, Event::Buffering(_)) && self.seeking.in_flight {
            return;
        }
        let (state, effect) = self.state.clone().on(event, self.options.playback);
        self.state = state;
        match effect {
            Some(Effect::Open) => self.open(),
            Some(Effect::Run) => self.with_pipeline(Pipeline::run),
            Some(Effect::Hold) => self.with_pipeline(Pipeline::hold),
            Some(Effect::Rewind) => self.with_pipeline(|pipeline| {
                pipeline.seek(Duration::ZERO);
                pipeline.run();
            }),
            None => {}
        }
    }

    /// Reads the position. While a seek runs, the pipeline still reports
    /// where it was, so the requested spot stands until it lands. Returns
    /// whether the state changed.
    pub fn poll(&mut self) -> bool {
        if self.seeking.in_flight || self.seeking.next.is_some() {
            return false;
        }
        let Some(progress) = self.pipeline.as_ref().map(Pipeline::progress) else {
            return false;
        };
        let changed = self.state.progress() != Some(progress);
        if changed {
            self.handle(Event::Progress(progress));
        }
        changed
    }

    /// Seeks to `fraction` of the duration, once it is known.
    pub fn seek(&mut self, fraction: f32) {
        let Some(progress) = self.state.progress() else {
            return;
        };
        let Some(duration) = progress.duration else {
            return;
        };
        let position = duration.mul_f32(fraction.clamp(0., 1.));
        match self.seeking.in_flight {
            true => self.seeking.next = Some(position),
            false => self.start_seek(position),
        }
        self.handle(Event::Progress(Progress {
            position,
            ..progress
        }));
    }

    /// The pipeline settled: start the seek that waited, if any.
    pub fn settled(&mut self) {
        self.seeking.in_flight = false;
        if let Some(position) = self.seeking.next.take() {
            self.start_seek(position);
        }
    }

    #[cfg(test)]
    pub fn seeking(&self) -> bool {
        self.seeking.in_flight || self.seeking.next.is_some()
    }

    pub fn set_sound(&mut self, sound: Sound) {
        self.sound = sound;
        self.with_pipeline(|pipeline| pipeline.set_gain(sound.gain()));
    }

    /// Frames come at `size` from now on. A paused clip seeks where it stands
    /// so its still is redrawn at the new size.
    pub fn resize(&mut self, size: (u32, u32)) {
        if self.options.size == size {
            return;
        }
        self.options.size = size;
        self.with_pipeline(|pipeline| pipeline.set_size(size));
        if let PlayerState::Paused(progress) = &self.state
            && !self.seeking.in_flight
        {
            let position = progress.position;
            self.start_seek(position);
        }
    }

    /// The GPU scaler refused this clip: reopen it on the CPU, keeping its
    /// state, so it plays instead of failing.
    pub fn fall_back_to_cpu(&mut self) {
        if !self.gpu || matches!(self.state, PlayerState::Failed(_)) {
            return;
        }
        self.gpu = false;
        self.pipeline = None;
        self.seeking = Seeking::default();
        self.open();
    }

    pub fn frames(&self) -> Arc<FrameSlot> {
        self.frames.clone()
    }

    #[cfg(test)]
    pub fn take_frame(&self) -> Option<Frame> {
        self.frames.take()
    }

    fn start_seek(&mut self, position: Duration) {
        self.seeking.in_flight = self
            .pipeline
            .as_ref()
            .is_some_and(|pipeline| pipeline.seek(position));
    }

    fn open(&mut self) {
        let uri = self.uri.clone();
        let size = self.options.size;
        let options = Options {
            playback: self.options.playback,
            size,
            audio: self.options.audio,
        };
        let frames = self.frames.clone();
        let signals = self.signals.clone();
        let gpu = self.gpu;
        crate::runtime::RUNTIME.spawn_blocking(move || {
            let result = Pipeline::open(&uri, &options, gpu, frames, signals.clone());
            let _ = signals.unbounded_send(Signal::Opened { result, size });
        });
    }

    /// Installs a pipeline opened on the background pool, reconciling any
    /// sound, resize, or pause changes that arrived while it was opening.
    pub fn finish_open(&mut self, result: Result<Pipeline>, opened_size: (u32, u32)) {
        match result {
            Ok(pipeline) => {
                if matches!(self.state, PlayerState::Failed(_)) {
                    return;
                }
                // Opened on the GPU before it refused the clip; the CPU one
                // is on its way.
                if !self.gpu && pipeline.on_gpu() {
                    return;
                }
                pipeline.set_gain(self.sound.gain());
                if opened_size != self.options.size {
                    pipeline.set_size(self.options.size);
                }
                if matches!(self.state, PlayerState::Paused(_)) {
                    pipeline.hold();
                }
                self.pipeline = Some(pipeline);
            }
            Err(error) => {
                tracing::error!("media player: failed to open media: {error:#}");
                self.handle(Event::Failed(error.to_string().into()));
            }
        }
    }

    fn with_pipeline(&self, action: impl FnOnce(&Pipeline)) {
        if let Some(pipeline) = &self.pipeline {
            action(pipeline);
        }
    }
}
