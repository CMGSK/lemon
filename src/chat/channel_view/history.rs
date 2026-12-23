use gpui_kit::*;

use super::{ChannelView, PAGE_SIZE};
use crate::chat::timeline::Change;
use crate::prefetch;
use fluxer_client::{MessagePage, Session};
use fluxer_model::{ChannelId, Message};

const WINDOW_ROWS: usize = PAGE_SIZE * 6;

pub type NewestPage = prefetch::Pending<Vec<Message>>;

pub(super) enum History {
    Idle,
    Loading { _request: Task<()> },
    Complete,
    Failed(SharedString),
}

impl ChannelView {
    pub(super) fn load_older(&mut self, cx: &mut Context<Self>) {
        if !matches!(self.history, History::Idle) {
            return;
        }
        let (session, channel) = (self.session.clone(), self.channel);
        let before = self.timeline.oldest_id();
        let page = prefetch::request(async move {
            session
                .messages(
                    &channel,
                    before
                        .as_ref()
                        .map_or(MessagePage::Latest, MessagePage::Before),
                    PAGE_SIZE,
                )
                .await
        });
        self.load(page, cx);
    }

    pub(super) fn load_newer(&mut self, cx: &mut Context<Self>) {
        if !matches!(self.newer, History::Idle) {
            return;
        }
        self.live_during_fetch = false;
        let Some(after) = self.timeline.newest_id() else {
            self.scroll_to_end(cx);
            return;
        };
        let session = self.session.clone();
        let channel = self.channel;
        let page = prefetch::request(async move {
            session
                .messages(&channel, MessagePage::After(&after), PAGE_SIZE)
                .await
        });
        if let Some(request) = prefetch::deliver(self, page, cx, Self::take_newer) {
            self.newer = History::Loading { _request: request };
        }
    }

    fn take_newer(&mut self, page: Result<Vec<Message>, SharedString>, cx: &mut Context<Self>) {
        let page = match page {
            Ok(page) => page,
            Err(error) => {
                self.newer = History::Failed(error);
                cx.notify();
                return;
            }
        };
        let complete = page.len() < PAGE_SIZE && !self.live_during_fetch;
        let (mut added, mut changed) = (0, false);
        for message in page {
            let Some(change) = self.timeline.receive(message, self.session.media()) else {
                continue;
            };
            if matches!(change, Change::Inserted(_)) {
                if added == 0 {
                    self.scroller.pause_following_tail();
                }
                added += 1;
            }
            self.follow(change);
            changed = true;
        }
        if changed {
            self.sync_animated_rows(cx);
        }
        self.newer = if complete {
            History::Complete
        } else {
            History::Idle
        };
        if added > 0 {
            self.trim_history(cx);
            self.sync_recent_speakers(cx);
        }
        if self.live_during_fetch && added < PAGE_SIZE {
            self.load_newer(cx);
        }
        cx.notify();
    }

    pub(super) fn trim_history(&mut self, cx: &mut Context<Self>) {
        let len = self.timeline.len();
        if len <= WINDOW_ROWS {
            return;
        }
        let top = self.scroller.logical_scroll_top().item_ix;
        let from_front = self.scroller.is_following_tail() || top >= len / 2;
        if (from_front && matches!(self.history, History::Loading { .. }))
            || (!from_front && matches!(self.newer, History::Loading { .. }))
        {
            return;
        }
        let keep = if from_front {
            WINDOW_ROWS.max(len.saturating_sub(top))
        } else {
            WINDOW_ROWS.max(top + WINDOW_ROWS / 2)
        };
        let removed = self.timeline.trim(keep, from_front);
        if removed.is_empty() {
            return;
        }
        if from_front {
            self.history = History::Idle;
        } else {
            self._catching_up = None;
            self.newer = History::Idle;
        }
        self.splice_scroller(removed, 0);
        self.remeasure_scroller(0..1);
        self.sync_animated_rows(cx);
    }

    pub(super) fn load(&mut self, page: prefetch::Pending<Vec<Message>>, cx: &mut Context<Self>) {
        if let Some(request) = prefetch::deliver(self, page, cx, Self::take_page) {
            self.history = History::Loading { _request: request };
            if self.timeline.is_empty() {
                cx.notify();
            } else {
                self.sync_history_pill(cx);
            }
        }
    }

    fn take_page(&mut self, page: Result<Vec<Message>, SharedString>, cx: &mut Context<Self>) {
        self.history = match page {
            Ok(page) => {
                let complete = page.len() < PAGE_SIZE;
                self.acknowledge(&page, cx);
                let added = self.timeline.prepend(page, self.session.media());
                self.sync_recent_speakers(cx);
                self.sync_animated_rows(cx);
                self.splice_scroller(0..0, added);
                self.remeasure_scroller(0..1);
                self.remeasure_scroller(added..added + 1);
                if complete {
                    History::Complete
                } else {
                    History::Idle
                }
            }
            Err(error) => History::Failed(error),
        };
        self.trim_history(cx);
        self.sync_history_pill(cx);
        cx.notify();
    }

    pub(super) fn acknowledge(&mut self, page: &[Message], cx: &mut Context<Self>) {
        let confirmed = self.sends.update(cx, |sends, _| {
            page.iter()
                .filter_map(|message| sends.acknowledge(message))
                .collect::<Vec<_>>()
        });
        for nonce in confirmed {
            if let Some(change) = self.timeline.remove_pending(&nonce) {
                self.apply_change(change, cx);
            }
        }
    }

    pub fn catch_up(&mut self, newest: NewestPage, cx: &mut Context<Self>) {
        if !matches!(self.newer, History::Complete) {
            return;
        }
        match (&self.history, self.timeline.oldest_id()) {
            (History::Loading { .. }, None) => return,
            (History::Failed(_), None) => return self.load(newest, cx),
            _ => {}
        }
        self.reaction_toggles.start_catch_up();
        self._catching_up = prefetch::deliver(self, newest, cx, Self::caught_up);
    }

    fn caught_up(
        &mut self,
        mut newest: Result<Vec<Message>, SharedString>,
        cx: &mut Context<Self>,
    ) {
        self.reaction_toggles.finish_catch_up(
            newest.as_deref_mut().unwrap_or_default(),
            |id, emoji| {
                self.timeline
                    .reactions(id)
                    .map(|reactions| reactions.mine(emoji))
            },
        );
        let Ok(page) = newest else { return };
        self.acknowledge(&page, cx);
        let whole = page.len() < PAGE_SIZE;
        let media = self.session.media();
        match self.timeline.catch_up(&page, whole, media) {
            Some(changes) => {
                if !changes.is_empty() {
                    self.sync_recent_speakers(cx);
                }
                for change in changes {
                    self.apply_change(change, cx);
                }
                self.trim_history(cx);
            }
            None => {
                self.timeline.restart(page, media);
                self.sync_recent_speakers(cx);
                self.animated_rows.borrow_mut().clear();
                self.history = if whole {
                    History::Complete
                } else {
                    History::Idle
                };
                let count = self.timeline.len();
                self.scroller.reset(count);
                self.scroller.set_follow_mode(FollowMode::Tail);
                self.set_scrolled_up(false, cx);
                self.sync_history_pill(cx);
                cx.notify();
            }
        }
    }

    pub(super) fn retry_history(&mut self, cx: &mut Context<Self>) {
        if matches!(self.newer, History::Failed(_)) {
            self.newer = History::Idle;
            self.load_newer(cx);
        } else {
            self.history = History::Idle;
            self.load_older(cx);
        }
        cx.notify();
    }

    pub(super) fn sync_history_pill(&self, cx: &mut App) {
        let shown = matches!(self.history, History::Loading { .. })
            && !self.timeline.is_empty()
            && self.scroller.logical_scroll_top().item_ix == 0;
        self.history_pill
            .update(cx, |pill, cx| pill.set_shown(shown, cx));
    }
}

pub fn newest_page(session: &Session, channel: &ChannelId) -> NewestPage {
    let (session, channel) = (session.clone(), *channel);
    prefetch::request(async move {
        session
            .messages(&channel, MessagePage::Latest, PAGE_SIZE)
            .await
    })
}
