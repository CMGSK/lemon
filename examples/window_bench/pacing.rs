//! When each new frame reached the screen's renderer, and how evenly.

use std::sync::Mutex;
use std::time::{Duration, Instant};

use serde_json::json;

/// A gap this long at 60 fps means at least one frame was skipped.
const LATE: Duration = Duration::from_micros(25_000);

#[derive(Default)]
pub struct Pacing {
    shown: Mutex<Vec<Instant>>,
}

impl Pacing {
    pub fn record(&self) {
        self.shown.lock().unwrap().push(Instant::now());
    }

    pub fn count(&self) -> usize {
        self.shown.lock().unwrap().len()
    }

    /// Frame rate and the gaps between frames shown from `from` to `to`.
    pub fn between(&self, from: Instant, to: Instant) -> serde_json::Value {
        let shown: Vec<Instant> = self
            .shown
            .lock()
            .unwrap()
            .iter()
            .copied()
            .filter(|at| (from..to).contains(at))
            .collect();
        let mut gaps: Vec<f64> = shown
            .windows(2)
            .map(|pair| (pair[1] - pair[0]).as_secs_f64() * 1000.0)
            .collect();
        let late = gaps
            .iter()
            .filter(|&&gap| gap > LATE.as_secs_f64() * 1000.0)
            .count();
        gaps.sort_by(f64::total_cmp);
        let percentile = |p: f64| {
            (!gaps.is_empty()).then(|| gaps[((gaps.len() - 1) as f64 * p).round() as usize])
        };
        json!({
            "frames": shown.len(),
            "fps": shown.len() as f64 / (to - from).as_secs_f64(),
            "gap_ms_p50": percentile(0.5),
            "gap_ms_p95": percentile(0.95),
            "gap_ms_p99": percentile(0.99),
            "gap_ms_max": gaps.last(),
            "late_gaps": late,
        })
    }
}
