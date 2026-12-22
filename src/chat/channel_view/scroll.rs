use std::ops::Range;

use gpui_kit::*;

use super::history::History;
use super::row_key::RowKey;
use super::{ChannelView, PAGE_SIZE};

const PREFETCH_ROWS: usize = 40;

impl ChannelView {
    pub(super) fn remeasure_moving_rows(&mut self, cx: &App) {
        let (timeline, scroller) = (&self.timeline, &self.scroller);
        let resized = |key: &RowKey| {
            if let Some(index) = key.index(timeline)
                && index < scroller.item_count()
            {
                scroller.remeasure_items(index..index + 1);
            }
        };
        self.row_gaps.advance(cx, resized);
        self.row_arrivals.advance(cx, resized);
    }

    pub(super) fn set_scrolled_up(&mut self, up: bool, cx: &mut App) {
        if up != self.scrolled_up {
            self.scrolled_up = up;
            self.jump_button.update(cx, |btn, cx| btn.set_shown(up, cx));
        }
    }

    pub(super) fn on_scrolled(&mut self, cx: &mut Context<Self>) {
        let top = self.scroller.logical_scroll_top().item_ix;
        if top < PREFETCH_ROWS {
            self.load_older(cx);
        }
        if top + PREFETCH_ROWS + PAGE_SIZE >= self.timeline.len()
            || self.scroller.is_following_tail()
        {
            self.load_newer(cx);
        }
        self.sync_history_pill(cx);
        let up = !matches!(self.newer, History::Complete) || self.is_scrolled_up();
        self.set_scrolled_up(up, cx);
    }

    fn is_scrolled_up(&self) -> bool {
        let max = self.scroller.max_offset_for_scrollbar().y;
        if max <= px(0.) || self.scroller.is_following_tail() {
            return false;
        }
        if self.scroller.is_scrolled_to_end().unwrap_or(false) {
            return false;
        }
        -self.scroller.scroll_px_offset_for_scrollbar().y < max - px(2.)
    }

    pub(super) fn is_scrolled_up_for_render(&self) -> bool {
        self.scroller.max_offset_for_scrollbar().y > px(0.)
            && !self.scroller.is_following_tail()
            && !self.scroller.is_scrolled_to_end().unwrap_or(false)
    }

    pub(super) fn scroll_to_end(&mut self, cx: &mut Context<Self>) {
        if !matches!(self.newer, History::Complete) {
            self.newer = History::Complete;
            self.history = History::Idle;
            self.timeline.restart(Vec::new(), self.session.media());
            self.animated_rows.borrow_mut().clear();
            self.scroller.reset(self.timeline.len());
            self.load_older(cx);
        }
        self.scroller.set_follow_mode(FollowMode::Tail);
        self.scroller.scroll_to_end();
        self.set_scrolled_up(false, cx);
        cx.notify();
    }

    pub(super) fn splice_scroller(&self, old_range: Range<usize>, count: usize) {
        if old_range.start > old_range.end || old_range.end > self.scroller.item_count() {
            return;
        }
        let neighbor = old_range.start.checked_sub(1);
        self.scroller.splice(old_range, count);
        if let Some(last) = self.scroller.item_count().checked_sub(1) {
            self.scroller.remeasure_items(last..last + 1);
            if let Some(neighbor) = neighbor.filter(|neighbor| *neighbor != last) {
                self.scroller.remeasure_items(neighbor..neighbor + 1);
            }
        }
    }

    pub(super) fn remeasure_scroller(&self, range: Range<usize>) {
        if range.start <= range.end && range.end <= self.scroller.item_count() {
            self.scroller.remeasure_items(range);
        }
    }
}
