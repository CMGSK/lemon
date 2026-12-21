use std::ops::Range;
use std::time::Instant;

use gpui_kit::*;

use super::FlatRow;
use lemon_theme::motion;

pub(super) struct Fold {
    pub rows: Range<usize>,
    pub opening: bool,
    start: Instant,
}

impl Fold {
    pub fn new(rows: Range<usize>, opening: bool) -> Self {
        Self {
            rows,
            opening,
            start: Instant::now(),
        }
    }

    pub fn progress(&self, window: &mut Window, cx: &App) -> f32 {
        motion::since(self.start, motion::EXPRESSIVE, window, cx)
    }

    pub fn shown(&self, rows: &[FlatRow], at: usize, window: &mut Window, cx: &App) -> Option<f32> {
        if !self.rows.contains(&at) || stays_folded(rows, at) {
            return None;
        }
        let progress = self.progress(window, cx);
        Some(if self.opening {
            progress
        } else {
            1. - progress
        })
    }
}

fn stays_folded(rows: &[FlatRow], at: usize) -> bool {
    rows[..=at]
        .iter()
        .rev()
        .find_map(|row| match row {
            FlatRow::Channel { selected, .. } => Some(*selected),
            FlatRow::Category { .. } => Some(false),
            FlatRow::LiveVoiceMember(_) | FlatRow::VoiceMember(_) => None,
        })
        .unwrap_or(false)
}
