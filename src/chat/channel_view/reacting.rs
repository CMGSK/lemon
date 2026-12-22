use gpui_kit::*;

use super::ChannelView;
use crate::chat::reaction_toggles::settle;
use crate::emoji::picker::recents;
use crate::runtime::spawn_mutation;
use fluxer_model::{MessageId, ReactionEmoji};

impl ChannelView {
    pub fn react(
        &mut self,
        message: &MessageId,
        emoji: ReactionEmoji,
        mine: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(change) = self
            .timeline
            .react(message, |reactions| reactions.set_mine(&emoji, mine))
        else {
            return;
        };
        self.apply_change(change, cx);
        if mine && emoji.id.is_none() {
            recents::remember(&emoji.name, cx);
        }
        self.send_reaction(*message, emoji, mine, window, cx);
    }

    fn send_reaction(
        &mut self,
        message: MessageId,
        emoji: ReactionEmoji,
        mine: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(latest) = self.reaction_toggles.want(&message, &emoji, mine) else {
            return;
        };
        let (session, channel) = (self.session.clone(), self.channel);
        spawn_mutation(
            window,
            cx,
            settle(session, channel, message, emoji.clone(), !mine, latest),
            move |this, result, window, cx| {
                let wanted = this.reaction_toggles.finish(&message, &emoji);
                let (Ok(settled), Some(wanted)) = (result, wanted) else {
                    return;
                };
                if settled.on == wanted {
                    return;
                }
                if !settled.refused {
                    this.send_reaction(message, emoji, wanted, window, cx);
                } else if let Some(change) = this
                    .timeline
                    .react(&message, |reactions| reactions.set_mine(&emoji, settled.on))
                {
                    this.apply_change(change, cx);
                }
            },
        )
        .detach();
    }

    pub fn toggle_reaction(
        &mut self,
        message: &MessageId,
        emoji: ReactionEmoji,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let mine = self
            .timeline
            .reactions(message)
            .is_some_and(|reactions| reactions.mine(&emoji));
        self.react(message, emoji, !mine, window, cx);
    }
}
