use gpui_kit::assets::IconName;
use gpui_kit::component::h_flex;
use gpui_kit::*;

use super::Composer;
use fluxer_model::MessageId;
use lemon_components::button::{Button, IconButton};
use lemon_components::text::EmojiText;
use lemon_theme::tokens::{GUTTER, Radius, TextSize, Tokens};

pub(super) const REPLY_ROOM: Pixels = px(35.);

#[derive(Clone)]
pub struct Replying {
    pub id: MessageId,
    pub author: SharedString,
    pub mention: Option<bool>,
}

pub enum ReplyEvent {
    Jump(MessageId),
    Changed,
}

impl Composer {
    pub fn reply_to(&mut self, replying: Replying, window: &mut Window, cx: &mut Context<Self>) {
        self.set_reply(Some(replying), cx);
        self.focus(window, cx);
    }

    pub fn replying_to(&self) -> Option<&MessageId> {
        self.reply.as_ref().map(|reply| &reply.id)
    }

    pub fn stop_replying_to(&mut self, id: &MessageId, cx: &mut Context<Self>) {
        if self.replying_to() == Some(id) {
            self.set_reply(None, cx);
        }
    }

    pub(super) fn set_reply(&mut self, reply: Option<Replying>, cx: &mut Context<Self>) {
        self.reply = reply;
        cx.emit(ReplyEvent::Changed);
        cx.notify();
    }

    fn toggle_reply_mention(&mut self, cx: &mut Context<Self>) {
        if let Some(mention) = self.reply.as_mut().and_then(|reply| reply.mention.as_mut()) {
            *mention = !*mention;
            cx.notify();
        }
    }

    pub(super) fn render_reply(
        &self,
        reply: &Replying,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let t = Tokens::get(cx);
        let (ink, ink_muted, hairline, bar) = (t.ink, t.ink_muted, t.hairline, t.bar());
        let card_r = t.radius_within(Radius::Sheet, GUTTER);
        let id = reply.id;
        let target = h_flex()
            .id("reply-target")
            .flex_1()
            .min_w_0()
            .gap_1()
            .cursor_pointer()
            .child("Replying to")
            .child(
                div()
                    .min_w_0()
                    .truncate()
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(ink)
                    .child(EmojiText::new(reply.author.clone())),
            )
            .on_click(cx.listener(move |_, _, _, cx| cx.emit(ReplyEvent::Jump(id))));
        let mention = reply.mention.map(|on| {
            let (label, tip) = match on {
                true => (
                    "ON",
                    "Click to disable pinging the user you're replying to.",
                ),
                false => (
                    "OFF",
                    "Click to enable pinging the user you're replying to.",
                ),
            };
            Button::new("reply-mention", label)
                .icon(IconName::AtSign)
                .small()
                .toggled(on)
                .tip(tip)
                .on_click(cx.listener(|this, _, _, cx| this.toggle_reply_mention(cx)))
        });
        h_flex()
            .gap_2()
            .pl(px(14.))
            .pr(px(6.))
            .py(px(4.))
            .text_size(TextSize::Body)
            .text_color(ink_muted)
            .rounded_t(card_r)
            .bg(bar)
            .border_b_1()
            .border_color(hairline)
            .child(target)
            .children(mention)
            .child(
                IconButton::new("cancel-reply", IconName::Close, "Cancel reply")
                    .small()
                    .on_click(cx.listener(|this, _, _, cx| this.set_reply(None, cx))),
            )
    }
}
