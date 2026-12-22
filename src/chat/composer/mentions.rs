use gpui_kit::component::input::TextareaState;
use gpui_kit::*;

use super::Composer;
use crate::chat::mention_completion::MentionCompletion;
use crate::chat::mention_query::{Query, active_query};
use crate::chat::mention_target::MentionTarget;

pub(super) struct Mentions {
    pub(super) completion: Entity<MentionCompletion>,
    pub(super) scroll: ScrollHandle,
    _changed: Subscription,
}

impl Mentions {
    fn reveal_selected(&self, cx: &App) {
        self.scroll
            .scroll_to_item(self.completion.read(cx).selected());
    }
}

impl Composer {
    pub fn suggest_mentions(
        &mut self,
        completion: Entity<MentionCompletion>,
        cx: &mut Context<Self>,
    ) {
        self.mentions = Some(Mentions {
            _changed: cx.observe(&completion, |_, _, cx| cx.notify()),
            completion,
            scroll: ScrollHandle::new(),
        });
    }

    pub fn has_mentions(&self) -> bool {
        self.mentions.is_some()
    }

    pub fn set_recent_speakers(&self, speakers: Vec<MentionTarget>, cx: &mut Context<Self>) {
        if let Some(mentions) = &self.mentions {
            mentions.completion.update(cx, |completion, cx| {
                completion.set_recent_speakers(speakers, cx);
            });
        }
    }

    pub fn push_recent_speaker(
        &self,
        speaker: MentionTarget,
        limit: usize,
        cx: &mut Context<Self>,
    ) {
        if let Some(mentions) = &self.mentions {
            mentions.completion.update(cx, |completion, cx| {
                completion.push_recent_speaker(speaker, limit, cx);
            });
        }
    }

    pub(super) fn find_mention_query(&self, value: &str, cx: &mut Context<Self>) {
        let Some(mentions) = &self.mentions else {
            return;
        };
        let is_open = mentions.completion.read(cx).is_open();
        if !is_open && !value.contains('@') {
            return;
        }
        let input = self.input.read(cx);
        let pills: Vec<_> = input.tokens().iter().map(|pill| pill.range()).collect();
        let query = active_query(value, input.cursor(), &pills);
        let has_query = query.is_some();
        mentions
            .completion
            .update(cx, |completion, cx| completion.query_changed(query, cx));
        if has_query {
            mentions.reveal_selected(cx);
        }
    }

    pub(super) fn open_mentions(&self, cx: &App) -> Option<&Mentions> {
        self.mentions
            .as_ref()
            .filter(|mentions| mentions.completion.read(cx).is_open())
    }

    pub(super) fn move_mention_selection(&mut self, by: isize, cx: &mut Context<Self>) {
        if let Some(mentions) = self.open_mentions(cx) {
            cx.stop_propagation();
            mentions
                .completion
                .update(cx, |completion, cx| completion.move_selection(by, cx));
            mentions.reveal_selected(cx);
        }
    }

    pub(super) fn accept_selected_mention(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(mentions) = self.open_mentions(cx) {
            cx.stop_propagation();
            let selected = mentions.completion.read(cx).selected();
            self.accept_mention(selected, window, cx);
        }
    }

    pub(super) fn dismiss_mentions(&mut self, cx: &mut Context<Self>) {
        if let Some(mentions) = self.open_mentions(cx) {
            cx.stop_propagation();
            mentions
                .completion
                .update(cx, |completion, cx| completion.dismiss(cx));
        }
    }

    pub(super) fn accept_mention(
        &mut self,
        index: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(mentions) = &self.mentions else {
            return;
        };
        let Some((query, target)) = mentions
            .completion
            .update(cx, |completion, cx| completion.accept(index, cx))
        else {
            return;
        };
        self.input.update(cx, |input, cx| {
            insert_mention(input, query, &target, window, cx);
        });
        self.focus(window, cx);
    }
}

fn insert_mention(
    input: &mut TextareaState,
    query: Query,
    target: &MentionTarget,
    window: &mut Window,
    cx: &mut Context<TextareaState>,
) {
    match target.inline_token() {
        Some(token) => {
            let end = query.range.start + token.text().len();
            if input
                .replace_range_with_token(query.range, token, window, cx)
                .is_err()
            {
                return;
            }
            input.set_selected_range(end..end, cx);
        }
        None => {
            input.set_selected_range(query.range, cx);
            input.replace(target.wire(), window, cx);
        }
    }
    input.insert(" ", window, cx);
}
