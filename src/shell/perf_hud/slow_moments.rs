use std::collections::VecDeque;
use std::path::Path;
use std::time::{Duration, Instant};

use gpui_kit::profiler::hang::{HangDetector, HangIncident, SerializedHangIncident};
use gpui_kit::profiler::journal::{ForegroundEvent, IntervalBoundary};
use gpui_kit::profiler::{UNKNOWN_REFRESH_FRAME_BUDGET, ViewTiming};
use gpui_kit::{App, SharedString};
use jiff::Timestamp;
use jiff::tz::TimeZone;

const HANG: Duration = Duration::from_millis(50);
const KEPT: usize = 500;
const CAUSES_KEPT: usize = 24;

pub(super) struct SlowMoments {
    detector: HangDetector,
    started: Instant,
    found: VecDeque<SlowMoment>,
    count: usize,
}

#[derive(Clone)]
pub(super) struct SlowMoment {
    pub took: SharedString,
    pub cause: SharedString,
    pub at: SharedString,
    pub details: SerializedHangIncident,
}

impl SlowMoments {
    pub fn new(cx: &App) -> Self {
        let journal = cx.foreground_journal();
        Self {
            started: Instant::now(),
            detector: HangDetector::new(journal, HANG, UNKNOWN_REFRESH_FRAME_BUDGET),
            found: VecDeque::new(),
            count: 0,
        }
    }

    pub fn collect(&mut self) {
        for incident in self.detector.poll() {
            if self.found.len() == KEPT {
                self.found.pop_front();
            }
            self.found
                .push_back(SlowMoment::new(&incident, self.started));
            self.count += 1;
        }
    }

    pub fn count(&self) -> usize {
        self.count
    }

    pub fn iter(&self) -> impl DoubleEndedIterator<Item = &SlowMoment> {
        self.found.iter()
    }
}

impl SlowMoment {
    fn new(incident: &HangIncident, started: Instant) -> Self {
        let now = Timestamp::now().to_zoned_datetime(TimeZone::system());
        Self {
            took: format!("{:.0} ms", work(incident).as_secs_f64() * 1e3).into(),
            cause: cause(incident),
            at: now.strftime("%H:%M:%S").to_string().into(),
            details: SerializedHangIncident::convert(started, incident, CAUSES_KEPT, Some(started)),
        }
    }
}

fn work(incident: &HangIncident) -> Duration {
    let longest = incident
        .contributors
        .first()
        .map_or(Duration::ZERO, ForegroundEvent::duration);
    let frame = match &incident.snapshot.boundary {
        IntervalBoundary::Presented(shown) => shown.frame.work(shown.presentation.present_start),
        _ => None,
    };
    frame.unwrap_or_default().max(longest)
}

fn cause(incident: &HangIncident) -> SharedString {
    match incident.contributors.first() {
        Some(ForegroundEvent::Draw(_) | ForegroundEvent::View(_)) => {
            slowest_view(incident).unwrap_or_else(|| "Drawing".into())
        }
        Some(ForegroundEvent::Input(input)) => input.kind.replace('_', " ").into(),
        Some(ForegroundEvent::Action(action)) => action.name.into(),
        Some(ForegroundEvent::TaskPoll(task)) => {
            let place = task.location;
            let file = Path::new(place.file()).file_name().unwrap_or_default();
            format!("Task {}:{}", file.display(), place.line()).into()
        }
        Some(ForegroundEvent::Present(_)) => "Showing the frame".into(),
        Some(ForegroundEvent::SmallPolls(_)) | None => "Many small tasks".into(),
    }
}

fn slowest_view(incident: &HangIncident) -> Option<SharedString> {
    let views = || {
        incident
            .snapshot
            .events
            .iter()
            .filter_map(|event| match event {
                ForegroundEvent::View(view) => Some(view),
                _ => None,
            })
    };
    let total = |of: &ViewTiming| -> Duration {
        views()
            .filter(|view| view.name == of.name)
            .map(|view| view.self_duration)
            .sum()
    };
    views()
        .max_by_key(|view| total(view))
        .map(|view| short(view.name).to_owned().into())
}

pub(super) fn short(type_name: &str) -> &str {
    let plain = type_name.split('<').next().unwrap_or(type_name);
    plain.rsplit("::").next().unwrap_or(plain)
}
