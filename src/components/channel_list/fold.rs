//! A category's rows growing in as it opens or shrinking away as it closes.
//! The list is virtualized, so closing rows stay in it until the fold ends
//! and the caller drops them.

use std::ops::Range;
use std::time::Instant;

use gpui_kit::*;

use super::FlatRow;
use crate::design::motion;

pub(super) struct Fold {
    /// The flat rows under the category's header.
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

    /// How far the fold has come, 0 to 1 eased.
    pub fn progress(&self, window: &mut Window, cx: &App) -> f32 {
        motion::since(self.start, motion::EXPRESSIVE, window, cx)
    }

    /// How much of row `at` shows, 0 to 1, or `None` when the fold leaves it
    /// alone.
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

/// Whether row `at` shows even while its category is folded: the chosen
/// channel and the people in it.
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
