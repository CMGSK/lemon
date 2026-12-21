use gpui_kit::assets::IconName;
use gpui_kit::component::h_flex;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use crate::call::mute_button::MuteButton;
use crate::call::{CallState, VoiceCall, voice_buttons};
use crate::stream::share_split::{Place, share_split};
use crate::stream::volume::StreamVolume;
use lemon_components::button::IconButton;
use lemon_components::control::Tone;
use lemon_components::feedback::Note;
use lemon_theme::surface::raised;
use lemon_theme::tokens::{BAR_HEIGHT, GUTTER, Radius, Tokens};

const BAR_INSET: f32 = 7.;

pub fn bar(
    call: &Entity<VoiceCall>,
    mute: &Entity<MuteButton>,
    stream_volume: &Entity<StreamVolume>,
    cx: &App,
) -> Div {
    let state = call.read(cx);
    let deafened = state.deafened();
    let sharing = match state.state() {
        CallState::Live(live) => Some(live.sharing()),
        _ => None,
    };
    let share = share_split(call, sharing, Place::Bar, cx);
    let t = Tokens::get(cx);
    let state = call.read(cx);
    let live = match state.state() {
        CallState::Live(live) => Some(live),
        _ => None,
    };
    let watching = live.is_some_and(|live| live.watching().is_some());
    let has_stream_audio = watching && state.stream_audio().is_some();
    let corner = t.radius_around(Radius::Control, BAR_INSET);
    let controls = raised(cx)
        .flex()
        .flex_none()
        .items_center()
        .h(px(BAR_HEIGHT))
        .rounded(corner)
        .px(px(10.))
        .gap(px(6.))
        .child(mute.clone())
        .child(voice_buttons::deafen(deafened).tile().large())
        .child(share)
        .child(div().w(px(1.)).h(px(22.)).mx(px(4.)).bg(t.hairline))
        .child(leave_button(call))
        .when(watching, |bar| bar.child(stop_watching_button(call)));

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
                .children(live.and_then(|live| live.audio_warning()).map(Note::error)),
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
                            .rounded(corner)
                            .pl(px(9.))
                            .pr(px(14.))
                            .child(stream_volume.clone()),
                    )
                }),
        )
}

fn leave_button(call: &Entity<VoiceCall>) -> IconButton {
    let call = call.clone();
    IconButton::new("leave-voice", IconName::PhoneOff, "Disconnect")
        .solid()
        .tone(Tone::Danger)
        .large()
        .on_click(move |_, _, cx| call.update(cx, |call, cx| call.leave(cx)))
}

fn stop_watching_button(call: &Entity<VoiceCall>) -> IconButton {
    let call = call.clone();
    IconButton::new("stop-watching", IconName::EyeOff, "Stop watching stream")
        .tile()
        .tone(Tone::Danger)
        .large()
        .on_click(move |_, _, cx| call.update(cx, |call, cx| call.watch(None, cx)))
}
