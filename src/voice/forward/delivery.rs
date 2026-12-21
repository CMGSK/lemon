//! One outstanding UI frame per viewer. A stopped gate rejects late callbacks.
use super::*;
/// The latest decoded frame of the watched stream.
#[derive(Clone)]
pub struct Frame {
    pub streamer: ParticipantIdentity,
    pub planes: Arc<Nv12Frame>,
    gate: Arc<Gate>,
}

impl Frame {
    pub fn active(&self) -> bool {
        !self.gate.stopped.load(Ordering::Acquire)
    }
    pub fn source_id(&self) -> u64 {
        self.gate.id
    }

    /// Call once the frame is on screen: it counts as shown, and the next
    /// one is handed over.
    pub fn request_next(&self) {
        self.gate.request_next();
    }

    /// Reports display pacing diagnostics (unexpected freeze stall and current
    /// adaptive jitter cushion) for Stats for Nerds.
    pub fn record_pacing(&self, freeze: Option<Duration>, jitter_buffer: Duration, uploaded: u64) {
        let c = &self.gate.counters;
        c.presented_at.store(c.now(), Ordering::Relaxed);
        if uploaded == 0 {
            c.imports.fetch_add(1, Ordering::Relaxed);
        } else {
            c.uploads.fetch_add(uploaded, Ordering::Relaxed);
        }
        self.gate.record_pacing(freeze, jitter_buffer);
    }
}

/// Demand-paced handoff directly from the decoder callback to the presenter's
/// `watch` channel, with zero intermediate Tokio task hops.
pub(super) struct Gate {
    id: u64,
    streamer: ParticipantIdentity,
    frames: watch::Sender<Option<Frame>>,
    counters: Arc<Counters>,
    stopped: AtomicBool,
    state: Mutex<GateState>,
}

struct GateState {
    ready: bool,
    pending: Option<Arc<Nv12Frame>>,
}

impl Gate {
    pub(super) fn new(
        streamer: ParticipantIdentity,
        frames: watch::Sender<Option<Frame>>,
        counters: Arc<Counters>,
    ) -> Arc<Self> {
        static NEXT_SOURCE: AtomicU64 = AtomicU64::new(0);
        Arc::new(Self {
            id: NEXT_SOURCE.fetch_add(1, Ordering::Relaxed),
            streamer,
            frames,
            counters,
            stopped: AtomicBool::new(false),
            state: Mutex::new(GateState {
                // Permit the first frame immediately before the view calls `request_next()`.
                ready: true,
                pending: None,
            }),
        })
    }

    pub(super) fn deliver(self: &Arc<Self>, planes: Arc<Nv12Frame>) {
        if self.stopped.load(Ordering::Acquire) {
            return;
        }
        let publish = {
            let mut state = self.state.lock().unwrap();
            if self.stopped.load(Ordering::Acquire) {
                return;
            }
            if state.ready {
                state.ready = false;
                Some(planes)
            } else {
                // Drop any superseded unshown frame right away so its VA-API
                // surface returns to the decoder pool immediately.
                if state.pending.replace(planes).is_some() {
                    self.counters.frames_dropped.fetch_add(1, Ordering::Relaxed);
                }
                None
            }
        };
        if let Some(planes) = publish {
            self.publish(planes);
        }
    }

    fn request_next(self: &Arc<Self>) {
        self.counters.shown.fetch_add(1, Ordering::Relaxed);
        if self.stopped.load(Ordering::Acquire) {
            return;
        }
        let next = {
            let mut state = self.state.lock().unwrap();
            if self.stopped.load(Ordering::Acquire) {
                return;
            }
            match state.pending.take() {
                Some(planes) => Some(planes),
                None => {
                    state.ready = true;
                    None
                }
            }
        };
        if let Some(planes) = next {
            self.publish(planes);
        }
    }

    fn publish(self: &Arc<Self>, planes: Arc<Nv12Frame>) {
        self.frames.send_if_modified(|slot| {
            if self.stopped.load(Ordering::Acquire) {
                return false;
            }
            *slot = Some(Frame {
                streamer: self.streamer.clone(),
                planes,
                gate: self.clone(),
            });
            true
        });
    }

    fn record_pacing(&self, freeze: Option<Duration>, jitter_buffer: Duration) {
        self.counters
            .jitter_buffer_nanos
            .store(jitter_buffer.as_nanos() as u64, Ordering::Relaxed);
        if let Some(duration) = freeze {
            self.counters.freezes.fetch_add(1, Ordering::Relaxed);
            self.counters
                .freeze_nanos
                .fetch_add(duration.as_nanos() as u64, Ordering::Relaxed);
        }
    }

    pub(super) fn stop(&self) {
        self.stopped.store(true, Ordering::Release);
        let mut state = self.state.lock().unwrap();
        state.pending = None;
    }
}

/// A watched frame's streamer and size, which change far less often than
/// the frames.
pub(in crate::voice) type FrameSize = Option<(ParticipantIdentity, (u32, u32))>;

/// Follows `frames` off the UI thread, so the UI wakes only when the frame
/// size changes or the stream comes or goes.
pub(in crate::voice) fn sizes(
    runtime: &tokio::runtime::Handle,
    mut frames: watch::Receiver<Option<Frame>>,
) -> watch::Receiver<FrameSize> {
    let (sender, sizes) = watch::channel(None);
    runtime.spawn(async move {
        loop {
            tokio::select! {
                changed = frames.changed() => if changed.is_err() {
                    return;
                },
                () = sender.closed() => return,
            }
            let frame = frames.borrow_and_update();
            sender.send_if_modified(|current| {
                let same = match (&*current, frame.as_ref()) {
                    (Some((streamer, size)), Some(frame)) => {
                        *streamer == frame.streamer && *size == frame.planes.size()
                    }
                    (None, None) => true,
                    _ => false,
                };
                if same {
                    return false;
                }
                *current = frame
                    .as_ref()
                    .map(|frame| (frame.streamer.clone(), frame.planes.size()));
                true
            });
        }
    });
    sizes
}

#[test]
fn late_decoder_callback_cannot_replace_a_new_stream() {
    let (tx, rx) = watch::channel(None);
    let make_gate = || Gate::new(ParticipantIdentity::from("a"), tx.clone(), Arc::default());
    let old = make_gate();
    let current = make_gate();
    let frame = Arc::new(Nv12Frame::from_cpu_nv12(2, 2, vec![0; 4], 2, vec![0; 2], 2));
    old.stop();
    current.deliver(frame.clone());
    old.publish(frame);
    assert_eq!(rx.borrow().as_ref().unwrap().gate.id, current.id);
    tx.send_replace(None);
}
