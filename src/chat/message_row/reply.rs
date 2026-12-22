use gpui_kit::assets::IconName;
use gpui_kit::component::{Icon, h_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use super::{AVATAR, GAP};
use crate::chat::timeline::{Original, Quote, Reply};
use crate::members::profile_trigger::{ProfileHandler, opens_profile};
use crate::widgets::ClickHandler;
use lemon_components::avatar::{self, UserAvatar};
use lemon_components::text::EmojiText;
use lemon_theme::tokens::{TextSize, Tokens};

const REPLY_HEIGHT: f32 = 18.;
const REPLY_AVATAR: f32 = 16.;
const REPLY_SPACING: f32 = 4.;
const SPINE_WIDTH: f32 = 2.;
const SPINE_RADIUS: f32 = 10.;
const SPINE_GAP: f32 = 3.;

pub(super) fn render_reply(
    reply: Reply,
    on_profile: Option<ProfileHandler>,
    on_jump: Option<ClickHandler>,
    cx: &App,
) -> impl IntoElement {
    let t = Tokens::get(cx);
    let top = REPLY_HEIGHT / 2. - SPINE_WIDTH / 2.;
    let spine = div()
        .absolute()
        .left(px(AVATAR / 2.))
        .top(px(top))
        .w(px(AVATAR / 2. + GAP - SPINE_GAP))
        .h(px(REPLY_HEIGHT + REPLY_SPACING + SPINE_GAP - top))
        .border_t(px(SPINE_WIDTH))
        .border_l(px(SPINE_WIDTH))
        .rounded_tl(px(SPINE_RADIUS))
        .border_color(t.ink_faint);
    let line = h_flex()
        .relative()
        .w_full()
        .h(px(REPLY_HEIGHT))
        .mb(px(REPLY_SPACING))
        .pl(px(AVATAR + GAP))
        .gap(px(4.))
        .text_size(TextSize::Body)
        .line_height(px(REPLY_HEIGHT))
        .text_color(t.ink_muted)
        .child(spine);
    let quote = match reply.original {
        Original::Shown(quote) => quote,
        Original::Deleted => return line.child(missing("Original message was deleted", cx)),
        Original::Unknown => return line.child(missing("Original message failed to load", cx)),
    };
    let Quote {
        author,
        by_webhook,
        text,
    } = quote;
    let on_profile = on_profile.filter(|_| !by_webhook);
    let avatar = div()
        .id("reply-avatar")
        .flex_none()
        .child(UserAvatar::new(author.name.clone(), author.avatar.clone()).size(px(REPLY_AVATAR)));
    let name = match reply.pinged {
        true => format!("@{}", author.name).into(),
        false => author.name.clone(),
    };
    let name = div()
        .id("reply-author")
        .flex_none()
        .max_w(relative(0.3))
        .truncate()
        .font_weight(FontWeight::MEDIUM)
        .text_color(t.ink_muted)
        .child(EmojiText::new(name));
    let (avatar, name) = match on_profile {
        Some(on_profile) => (
            opens_profile(avatar, author.clone(), on_profile.clone()),
            opens_profile(name, author, on_profile).hover(|name| name.underline()),
        ),
        None => (avatar, name),
    };
    let ink = t.ink;
    let preview = div()
        .id("reply-text")
        .flex_1()
        .min_w_0()
        .truncate()
        .map(|preview| match text {
            Some(text) => preview.child(EmojiText::rich("reply-quote", text)),
            None => preview.italic().child("Message contains attached media"),
        })
        .when_some(on_jump, |preview, on_jump| {
            preview
                .cursor_pointer()
                .hover(move |preview| preview.text_color(ink))
                .on_click(on_jump)
        });
    line.child(avatar).child(name).child(preview)
}

fn missing(reason: &'static str, cx: &App) -> impl IntoElement {
    let t = Tokens::get(cx);
    let size = px(REPLY_AVATAR);
    h_flex()
        .min_w_0()
        .gap(px(4.))
        .child(
            div()
                .flex_none()
                .size(size)
                .flex()
                .items_center()
                .justify_center()
                .rounded(avatar::corner(size, cx))
                .bg(t.well)
                .shadow(vec![t.edge()])
                .child(
                    Icon::new(IconName::Reply)
                        .size(px(10.))
                        .text_color(t.ink_muted),
                ),
        )
        .child(
            div()
                .min_w_0()
                .truncate()
                .italic()
                .text_color(t.ink_faint)
                .child(reason),
        )
}
