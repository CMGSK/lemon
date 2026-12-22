use std::time::Duration;

use gpui_kit::*;

use super::history::History;
use super::{ChannelView, PAGE_SIZE};
use crate::runtime::spawn_request;
use fluxer_client::{self as api, MessagePage};
use fluxer_model::{Message, MessageId};

const JUMP_HIGHLIGHT: Duration = Duration::from_secs(2);
const REVEAL_PADDING: Pixels = px(16.);

#[derive(Debug, PartialEq)]
pub(super) enum Reveal {
    Stay,
    By(Pixels),
    Unmeasured,
}

impl ChannelView {
    pub(super) fn jump_to(&mut self, id: &MessageId, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(index) = self.timeline.index_of(id) {
            self._fetching_jump = None;
            return self.reveal(index, id, window, cx);
        }
        let (session, channel, around) = (self.session.clone(), self.channel, *id);
        let id = *id;
        let request = async move {
            session
                .messages(&channel, MessagePage::Around(&around), PAGE_SIZE)
                .await
        };
        self._fetching_jump = Some(spawn_request(
            window,
            cx,
            request,
            move |this, page, window, cx| this.land_jump(&id, page, window, cx),
        ));
    }

    fn land_jump(
        &mut self,
        id: &MessageId,
        page: api::Result<Vec<Message>>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self._fetching_jump = None;
        let Ok(page) = page else { return };
        let Some(older) = page.iter().position(|message| message.id == *id) else {
            return;
        };
        if let Some(index) = self.timeline.index_of(id) {
            return self.reveal(index, id, window, cx);
        }
        self.acknowledge(&page, cx);
        self.timeline.restart(page, self.session.media());
        self.sync_recent_speakers(cx);
        self.animated_rows.borrow_mut().clear();
        self._catching_up = None;
        self.history = if older < PAGE_SIZE - 1 - PAGE_SIZE / 2 {
            History::Complete
        } else {
            History::Idle
        };
        self.newer = History::Idle;
        self.live_during_fetch = false;
        self.scroller.reset(self.timeline.len());
        self.scroller.set_follow_mode(FollowMode::Normal);
        self.set_scrolled_up(true, cx);
        self.sync_history_pill(cx);
        if let Some(index) = self.timeline.index_of(id) {
            self.reveal(index, id, window, cx);
        }
        cx.notify();
    }

    fn reveal(
        &mut self,
        index: usize,
        id: &MessageId,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let view = self.scroller.viewport_bounds();
        match reveal_step(view, self.scroller.bounds_for_item(index)) {
            Reveal::Stay => {}
            Reveal::By(distance) => self.scroller.scroll_by(distance),
            Reveal::Unmeasured => {
                self.scroller.scroll_to(ListOffset {
                    item_ix: index,
                    offset_in_item: px(0.),
                });
                if let Some(row) = self.scroller.bounds_for_item(index) {
                    self.scroller.scroll_by(settle_by(view, row));
                } else {
                    let scroller = self.scroller.clone();
                    window.on_next_frame(move |window, _| {
                        window.on_next_frame(move |window, _| {
                            if let Some(row) = scroller.bounds_for_item(index) {
                                scroller.scroll_by(settle_by(scroller.viewport_bounds(), row));
                                window.refresh();
                            }
                        });
                        window.refresh();
                    });
                }
            }
        }
        let clear = cx.spawn(async move |this, cx| {
            cx.background_executor().timer(JUMP_HIGHLIGHT).await;
            this.update(cx, |this, cx| {
                this.jumped = None;
                this.refresh_rows(cx);
            })
            .ok();
        });
        self.jumped = Some((*id, clear));
        self.refresh_rows(cx);
    }
}

pub(super) fn reveal_step(view: Bounds<Pixels>, row: Option<Bounds<Pixels>>) -> Reveal {
    match row {
        None => Reveal::Unmeasured,
        Some(row) if row.top() >= view.top() && row.bottom() <= view.bottom() => Reveal::Stay,
        Some(row) => Reveal::By(settle_by(view, row)),
    }
}

fn settle_by(view: Bounds<Pixels>, row: Bounds<Pixels>) -> Pixels {
    let at = ((view.size.height - row.size.height) / 2.).max(REVEAL_PADDING);
    row.top() - view.top() - at
}
