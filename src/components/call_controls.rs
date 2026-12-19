use gpui_kit::assets::IconName;
use gpui_kit::component::h_flex;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use crate::components::muted_voice_cue::muted_voice_cue;
use crate::components::share_split::{Place, share_split};
use crate::components::stream_volume::StreamVolume;
use crate::design::surface::{Tip as _, plain_button, raised, toggled};
use crate::design::tokens::{BAR_HEIGHT, GUTTER, Radius, Tokens};
use crate::voice::{CallState, VoiceCall, VoiceSwitches};

pub fn bar(
    call: &Entity<VoiceCall>,
    stream_volume: &Entity<StreamVolume>,
    window: &mut Window,
    cx: &mut App,
) -> Div {
    let state = call.read(cx);
    let (muted, deafened) = (state.muted(), state.deafened());
    let talking = state.muted_voice().read(cx).get();
    let sharing = match state.state() {
        CallState::Live(live) => Some(live.sharing()),
        _ => None,
    };
    let mute = mute_button(muted, talking, window, cx);
    let deafen = deafen_button(deafened, window, cx);
    let share = share_split(call, sharing, Place::Bar, window, cx);
    let t = Tokens::get(cx);
    let state = call.read(cx);
    let live = match state.state() {
        CallState::Live(live) => Some(live),
        _ => None,
    };
    let watching = live.is_some_and(|live| live.watching().is_some());
    let has_stream_audio = watching && state.stream_audio().is_some();
    let controls = raised(cx)
        .flex()
        .flex_none()
        .items_center()
        .h(px(BAR_HEIGHT))
        .px(px(10.))
        .gap(px(6.))
        .child(mute)
        .child(deafen)
        .child(share)
        .child(div().w(px(1.)).h(px(22.)).mx(px(4.)).bg(t.hairline))
        .child(leave_button(call, cx))
        .when(watching, |bar| bar.child(stop_watching_button(call, cx)));

    h_flex()
        .flex_none()
        .items_center()
        .px(px(GUTTER))
        .pb(px(GUTTER))
        .pt(px(2.))
        .gap(px(GUTTER))
        .child(
            div()
                .flex_1()
                .min_w_0()
                .px(px(6.))
                .text_xs()
                .text_color(t.danger)
                .when_some(
                    live.and_then(|live| live.audio_warning()),
                    |this, warning| this.child(warning),
                ),
        )
        .child(controls)
        .child(
            h_flex()
                .flex_1()
                .min_w_0()
                .justify_end()
                .when(has_stream_audio, |this| {
                    this.child(
                        raised(cx)
                            .flex()
                            .items_center()
                            .h(px(BAR_HEIGHT))
                            .pl(px(9.))
                            .pr(px(14.))
                            .child(stream_volume.clone()),
                    )
                }),
        )
}

/// A call bar button before any hover or fill.
fn shell(id: &'static str, icon: IconName, cx: &App) -> Stateful<Div> {
    plain_button(id, icon, cx)
        .size(px(36.))
        .rounded(Tokens::get(cx).radius(Radius::Control))
}

/// A call control in the dock's language.
fn control(id: &'static str, icon: IconName, lit: Option<Hsla>, cx: &App) -> Stateful<Div> {
    let t = Tokens::get(cx);
    let (hover, ink, well) = (t.hover, t.ink, t.well);
    let button = shell(id, icon, cx);
    match lit {
        Some(color) => button
            .bg(color.opacity(0.16))
            .text_color(color)
            .hover(move |s| s.bg(color.opacity(0.24))),
        None => button.bg(well).hover(move |s| s.bg(hover).text_color(ink)),
    }
}

fn mute_button(muted: bool, talking: f32, window: &mut Window, cx: &mut App) -> Stateful<Div> {
    let button = switch("mute", muted, IconName::MicOff, IconName::Mic, window, cx);
    muted_voice_cue(button, muted, talking, window, cx)
        .tip(if muted { "Unmute" } else { "Mute" })
        .on_click(|_, _, cx| VoiceSwitches::toggle_mute(cx))
}

fn deafen_button(deafened: bool, window: &mut Window, cx: &mut App) -> Stateful<Div> {
    switch(
        "deafen",
        deafened,
        IconName::HeadphoneOff,
        IconName::Headphones,
        window,
        cx,
    )
    .tip(if deafened { "Undeafen" } else { "Deafen" })
    .on_click(|_, _, cx| VoiceSwitches::toggle_deafen(cx))
}

/// A mic or headphone control, easing to red while it cuts you off.
fn switch(
    id: &'static str,
    off: bool,
    off_icon: IconName,
    on_icon: IconName,
    window: &mut Window,
    cx: &mut App,
) -> Stateful<Div> {
    let t = Tokens::get(cx);
    let (danger, well) = (t.danger, t.well);
    let button = shell(id, if off { off_icon } else { on_icon }, cx);
    toggled(button, id, off, danger, well, window, cx)
}

fn leave_button(call: &Entity<VoiceCall>, cx: &App) -> impl IntoElement {
    let t = Tokens::get(cx);
    let call = call.clone();
    plain_button("leave-voice", IconName::PhoneOff, cx)
        .w(px(48.))
        .h(px(36.))
        .rounded(t.radius(Radius::Control))
        .bg(t.danger)
        .text_color(white())
        .hover(|s| s.opacity(0.88))
        .tip("Disconnect")
        .on_click(move |_, _, cx| call.update(cx, |call, cx| call.leave(cx)))
}

fn stop_watching_button(call: &Entity<VoiceCall>, cx: &App) -> impl IntoElement {
    let t = Tokens::get(cx);
    let call = call.clone();
    control("stop-watching", IconName::EyeOff, Some(t.danger), cx)
        .tip("Stop watching stream")
        .on_click(move |_, _, cx| call.update(cx, |call, cx| call.watch(None, cx)))
}
