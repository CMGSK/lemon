//! The stream quality panel behind the chevron beside the share button: every
//! knob at once, one click each, instead of a submenu per knob.

use gpui_kit::assets::IconName;
use gpui_kit::component::{
    Sizable as _,
    button::{Button, ButtonVariants as _},
    h_flex,
    popover::Popover,
    v_flex,
};
use gpui_kit::*;

use crate::components::stream_quality::Knob;
use crate::design::tokens::Tokens;
use crate::voice::VoiceCall;

const WIDTH: Pixels = px(320.);

pub fn button(call: &Entity<VoiceCall>) -> impl IntoElement {
    let call = call.clone();
    Popover::new("share-settings")
        .anchor(Anchor::BottomLeft)
        .offset(px(8.))
        .trigger(
            Button::new("share-settings-trigger")
                .ghost()
                .small()
                .icon(IconName::ChevronUp)
                .tooltip("Stream quality"),
        )
        .content(move |_, _, cx| panel(&call, cx))
}

fn panel(call: &Entity<VoiceCall>, cx: &App) -> Div {
    let t = Tokens::get(cx);
    let sent = call.read(cx).share_settings();
    let limits = Some(sent.limits);
    let header = h_flex()
        .justify_between()
        .items_baseline()
        .child(
            div()
                .text_size(px(14.))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(t.ink)
                .child("Stream quality"),
        )
        .child(
            div()
                .text_size(px(12.))
                .text_color(t.ink_faint)
                .child(format!(
                    "Server max {} Mbps",
                    sent.limits.bitrate as f64 / 1_000_000.0
                )),
        );
    let knobs = Knob::ALL.map(|knob| {
        v_flex()
            .gap(px(6.))
            .child(
                div()
                    .text_size(px(12.))
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(t.ink_muted)
                    .child(knob.label()),
            )
            .child(knob.picker(sent.quality(), limits, true, cx))
    });
    v_flex()
        .w(WIDTH)
        .gap(px(14.))
        .child(header)
        .children(knobs)
        .child(
            div()
                .pt(px(10.))
                .border_t_1()
                .border_color(t.hairline)
                .text_size(px(12.))
                .text_color(t.ink_faint)
                .child("Saved for every call. A running share switches over."),
        )
}
