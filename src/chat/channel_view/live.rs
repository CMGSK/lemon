use gpui_kit::*;

use super::ChannelView;
use super::history::History;
use super::row_key::RowKey;
use crate::chat::mention_query::MAX_MEMBERS;
use crate::chat::row_gap::{Gone, Side};
use crate::chat::timeline::Change;
use fluxer_client::MessageEvent;
use fluxer_model::{Message, MessageId, ReactionChange, ReactionEvent};
use lemon_state::Nonce;

impl ChannelView {
    pub fn apply_live(&mut self, event: MessageEvent, cx: &mut Context<Self>) {
        if *event.channel_id() != self.channel {
            return;
        }
        if let MessageEvent::Deleted { id, .. } = &event {
            self.open_gap(id, cx);
        }
        let media = self.session.media();
        let mut replies = Vec::new();
        let change = match event {
            // Appending across an unloaded gap would skip messages on the next fetch.
            MessageEvent::Created(_) if !matches!(self.newer, History::Complete) => {
                self.live_during_fetch = true;
                return;
            }
            MessageEvent::Created(message) => self.created(message, cx),
            MessageEvent::Edited(message) => {
                replies = self
                    .timeline
                    .refresh_replies(&message.id, Some(&message), media);
                self.timeline.update(message, media)
            }
            MessageEvent::Deleted { id, .. } => {
                self.composer
                    .update(cx, |composer, cx| composer.stop_replying_to(&id, cx));
                replies = self.timeline.refresh_replies(&id, None, media);
                self.timeline.remove(&id)
            }
            MessageEvent::Reacted(event) => self.reacted(event),
        };
        for index in replies {
            self.apply_change(Change::Replaced(index), cx);
        }
        if let Some(change) = change {
            self.apply_change(change, cx);
            self.trim_history(cx);
        }
    }

    fn created(&mut self, message: Message, cx: &mut Context<Self>) -> Option<Change> {
        let media = self.session.media();
        let echoed = message
            .nonce
            .as_deref()
            .map(|nonce| RowKey::Pending(Nonce::new(nonce)))
            .filter(|pending| pending.index(&self.timeline).is_some());
        let change = self.timeline.receive(message, media);
        if let Some(pending) = echoed {
            self.settle_row(&pending, change);
        }
        match change {
            Some(Change::Inserted(at)) if at + 1 == self.timeline.len() => {
                if !self.scrolled_up
                    && let Some(entry) = self.timeline.get(at)
                {
                    self.row_arrivals.start(RowKey::of(&entry.delivery), cx);
                }
                if self.composer.read(cx).has_mentions()
                    && let Some(speaker) = self
                        .timeline
                        .get(at)
                        .and_then(|row| row.item.mention_target())
                {
                    self.composer.update(cx, |composer, cx| {
                        composer.push_recent_speaker(speaker, MAX_MEMBERS, cx);
                    });
                }
            }
            Some(_) => self.sync_recent_speakers(cx),
            None => {}
        }
        change
    }

    fn reacted(&mut self, event: ReactionEvent) -> Option<Change> {
        let me = self.me.id;
        let toggles = &self.reaction_toggles;
        let outrun = |change: &ReactionChange| match change {
            ReactionChange::Added { user, emoji } | ReactionChange::Removed { user, emoji } => {
                *user == me && toggles.pending(&event.message_id, emoji)
            }
            _ => false,
        };
        self.timeline.react(&event.message_id, |reactions| {
            event
                .changes
                .into_iter()
                .filter(|change| !outrun(change))
                .map(|change| reactions.apply(change, &me))
                .fold(false, |changed, this| changed | this)
        })
    }

    fn open_gap(&mut self, id: &MessageId, cx: &App) {
        let Some(index) = self.timeline.index_of(id) else {
            return;
        };
        let height = |index| Some(self.scroller.bounds_for_item(index)?.size.height);
        let neighbour = |index: Option<usize>, side| {
            let index = index?;
            let key = RowKey::of(&self.timeline.get(index)?.delivery);
            Some(((key, side), height(index)?))
        };
        let beside = neighbour(index.checked_add(1), Side::Above)
            .or_else(|| neighbour(index.checked_sub(1), Side::Below));
        if let Some((beside, beside_height)) = beside
            && let Some(gone_height) = height(index)
            && let Some(row) = self.timeline.get(index)
        {
            let gone = Gone {
                row: row.clone(),
                continues_group: self.timeline.continues_group(index),
            };
            self.row_gaps
                .open(beside, gone, (beside_height, gone_height), cx);
        }
    }

    pub(super) fn apply_change(&mut self, change: Change, cx: &mut Context<Self>) {
        if !matches!(change, Change::Inserted(at) if at + 1 == self.timeline.len()) {
            self.sync_animated_rows(cx);
        }
        self.follow(change);
        cx.notify();
    }

    pub(super) fn follow(&self, change: Change) {
        match change {
            Change::Inserted(at) => self.splice_scroller(at..at, 1),
            Change::Replaced(at) => self.remeasure_scroller(at..at + 1),
            Change::Removed(at) => self.splice_scroller(at..at + 1, 0),
            Change::Moved { from, to } => {
                self.splice_scroller(from..from + 1, 0);
                self.splice_scroller(to..to, 1);
            }
        }
    }
}
