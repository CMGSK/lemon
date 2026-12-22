use std::collections::VecDeque;
use std::time::Duration;

use gpui_kit::App;
use gpui_kit::profiler::UNKNOWN_REFRESH_FRAME_BUDGET;
use gpui_kit::profiler::journal::{
    ForegroundEvent, ForegroundJournalCollector, ForegroundJournalEntry, IntervalBoundary,
    PresentedFrame,
};
use hdrhistogram::Histogram;

pub(super) const RECENT: usize = 60;
pub(super) const LATE: f64 = 1.5;

pub(super) struct Pacing {
    journal: ForegroundJournalCollector,
    busy: Duration,
    displays: Vec<Display>,
    current: usize,
    recent: VecDeque<f64>,
    fps: Option<f64>,
}

pub(super) struct Display {
    refresh: Option<Duration>,
    interval: Histogram<u64>,
    drawing: Histogram<u64>,
    handover: Histogram<u64>,
    response: Histogram<u64>,
    pub late: Late,
}

#[derive(Default)]
pub(super) struct Late {
    pub lemon: u64,
    pub graphics: u64,
    pub desktop: u64,
}

#[derive(Default)]
struct Moving {
    frames: u32,
    time: Duration,
    slowest: f64,
}

impl Pacing {
    pub fn new(cx: &App) -> Self {
        Self {
            journal: cx.foreground_journal().collector(),
            busy: Duration::ZERO,
            displays: Vec::new(),
            current: 0,
            recent: VecDeque::with_capacity(RECENT),
            fps: None,
        }
    }

    pub fn collect(&mut self) {
        let mut moving = Moving::default();
        for entry in self.journal.collect_unseen().entries {
            match entry {
                ForegroundJournalEntry::Event(event) => self.busy += outside_drawing(&event),
                ForegroundJournalEntry::Boundary(IntervalBoundary::Presented(shown)) => {
                    let busy = std::mem::take(&mut self.busy);
                    self.record(&shown, busy, &mut moving);
                }
                ForegroundJournalEntry::Discontinuity { .. } => self.busy = Duration::ZERO,
                _ => {}
            }
        }
        self.fps =
            (moving.frames > 0).then(|| f64::from(moving.frames) / moving.time.as_secs_f64());
        if moving.frames > 0 {
            if self.recent.len() == RECENT {
                self.recent.pop_front();
            }
            self.recent.push_back(moving.slowest);
        }
    }

    pub fn fps(&self) -> Option<f64> {
        self.fps
    }

    pub fn recent(&self) -> &VecDeque<f64> {
        &self.recent
    }

    pub fn current(&self) -> Option<&Display> {
        self.displays.get(self.current)
    }

    pub fn displays(&self) -> impl Iterator<Item = &Display> {
        self.displays.iter()
    }

    pub fn frames(&self) -> u64 {
        self.displays.iter().map(Display::frames).sum()
    }

    fn record(&mut self, shown: &PresentedFrame, busy: Duration, moving: &mut Moving) {
        let refresh = shown.frame.refresh_interval;
        self.current = self
            .displays
            .iter()
            .position(|display| display.refresh == refresh)
            .unwrap_or_else(|| {
                self.displays.push(Display::new(refresh));
                self.displays.len() - 1
            });
        let display = &mut self.displays[self.current];
        display.record(shown, busy);
        if let Some(interval) = shown.presentation.animation_interval {
            moving.frames += 1;
            moving.time += interval;
            moving.slowest = moving
                .slowest
                .max(interval.div_duration_f64(display.budget()));
        }
    }
}

impl Display {
    fn new(refresh: Option<Duration>) -> Self {
        let empty = Histogram::new(3).expect("three digits is a valid precision");
        Self {
            refresh,
            interval: empty.clone(),
            drawing: empty.clone(),
            handover: empty.clone(),
            response: empty,
            late: Late::default(),
        }
    }

    pub fn hertz(&self) -> Option<f64> {
        self.refresh.map(|refresh| 1. / refresh.as_secs_f64())
    }

    pub fn budget(&self) -> Duration {
        self.refresh.unwrap_or(UNKNOWN_REFRESH_FRAME_BUDGET)
    }

    pub fn frames(&self) -> u64 {
        self.drawing.len()
    }

    pub fn moving(&self) -> u64 {
        self.interval.len()
    }

    pub fn timings(&self) -> [(&'static str, &Histogram<u64>); 4] {
        [
            ("Between frames", &self.interval),
            ("Drawing", &self.drawing),
            ("Handing to the GPU", &self.handover),
            ("Change to screen", &self.response),
        ]
    }

    fn record(&mut self, shown: &PresentedFrame, busy: Duration) {
        let presentation = &shown.presentation;
        let handover = presentation.present_duration();
        let keep = |times: &mut Histogram<u64>, took: Duration| {
            times.record(took.as_nanos() as u64).ok();
        };
        keep(&mut self.drawing, shown.frame.draw_duration());
        keep(&mut self.handover, handover);
        if let Some(changed) = shown.frame.dirty_at {
            keep(
                &mut self.response,
                presentation.present_end.duration_since(changed),
            );
        }
        let Some(interval) = presentation.animation_interval else {
            return;
        };
        keep(&mut self.interval, interval);
        let budget = self.budget();
        if interval <= budget.mul_f64(LATE) {
            return;
        }
        let work = shown.frame.work(presentation.present_start);
        let lemon = busy + work.unwrap_or_default();
        if lemon > budget {
            self.late.lemon += 1;
        } else if lemon + handover > budget {
            self.late.graphics += 1;
        } else {
            self.late.desktop += 1;
        }
    }
}

impl Late {
    pub fn total(&self) -> u64 {
        self.lemon + self.graphics + self.desktop
    }

    pub fn causes(&self) -> [(&'static str, u64); 3] {
        [
            ("Lemon", self.lemon),
            ("Graphics card", self.graphics),
            ("Desktop", self.desktop),
        ]
    }
}

fn outside_drawing(event: &ForegroundEvent) -> Duration {
    match event {
        ForegroundEvent::TaskPoll(_) | ForegroundEvent::Input(_) => event.duration(),
        ForegroundEvent::SmallPolls(polls) => polls.summary.total,
        _ => Duration::ZERO,
    }
}
