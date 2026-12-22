use gpui_kit::*;

use super::ChannelView;
use super::history::History;
use super::row_key::RowKey;
use crate::chat::composer::{Replying, Submit};
use crate::chat::row_motion::Motion;
use crate::chat::send_queue::{Pending, SendFinished};
use crate::chat::timeline::Change;
use fluxer_model::MessageId;
use lemon_state::Nonce;

impl ChannelView {
    pub(super) fn send(&mut self, mut submission: Submit, cx: &mut Context<Self>) {
        if !matches!(self.newer, History::Complete) {
            self.scroll_to_end(cx);
        }
        if let Some(emotes) = &self.emotes {
            submission.text =
                crate::chat::content::expand_emotes(&submission.text, &emotes.read(cx).emojis)
                    .into();
        }
        let send = Pending::new(submission);
        self.timeline.push_pending(self.me.clone(), &send);
        self.row_arrivals
            .start(RowKey::Pending(send.nonce.clone()), cx);
        let at = self.scroller.item_count();
        self.splice_scroller(at..at, 1);
        self.scroller.set_follow_mode(FollowMode::Tail);
        self.scroller.scroll_to_end();
        self.set_scrolled_up(false, cx);
        self.sends
            .update(cx, |sends, cx| sends.enqueue(&self.channel, send, cx));
        cx.notify();
    }

    pub(super) fn retry_send(&mut self, nonce: &Nonce, cx: &mut Context<Self>) {
        if self
            .sends
            .update(cx, |sends, cx| sends.retry(&self.channel, nonce, cx))
            && let Some(change) = self.timeline.retry(nonce)
        {
            self.apply_change(change, cx);
        }
    }

    pub(super) fn send_finished(&mut self, event: &SendFinished, cx: &mut Context<Self>) {
        if event.channel != self.channel {
            return;
        }
        let pending = RowKey::Pending(event.nonce.clone());
        let change = match &event.result {
            Ok(message) => {
                let change =
                    self.timeline
                        .confirm(&event.nonce, message.clone(), self.session.media());
                self.settle_row(&pending, change);
                change
            }
            Err(error) => {
                self.row_motions.start(pending, Motion::Fail);
                self.timeline.fail(&event.nonce, error.clone())
            }
        };
        if let Some(change) = change {
            self.apply_change(change, cx);
            self.trim_history(cx);
        }
    }

    pub(super) fn settle_row(&mut self, pending: &RowKey, change: Option<Change>) {
        if let Some(Change::Replaced(at) | Change::Moved { to: at, .. }) = change
            && let Some(entry) = self.timeline.get(at)
        {
            let sent = RowKey::of(&entry.delivery);
            self.row_motions.rekey(pending, sent.clone());
            self.row_gaps.rekey(pending, sent.clone());
            self.row_arrivals.rekey(pending, sent.clone());
            self.row_motions.start(sent, Motion::Settle);
        }
    }

    pub(super) fn start_reply(
        &mut self,
        id: &MessageId,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(entry) = self
            .timeline
            .index_of(id)
            .and_then(|index| self.timeline.get(index))
            .map(|row| &row.item)
        else {
            return;
        };
        let can_mention = entry.author.id != self.me.id && !entry.by_webhook;
        let replying = Replying {
            id: *id,
            author: entry.author.name.clone(),
            mention: can_mention.then_some(true),
        };
        self.composer
            .update(cx, |composer, cx| composer.reply_to(replying, window, cx));
    }
}
