use gpui_kit::assets::IconName;
use gpui_kit::component::{
    ActiveTheme as _, Disableable as _, Sizable as _,
    button::{Button, ButtonVariant, ButtonVariants as _},
    h_flex,
};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use crate::components::share_settings_menu;
use crate::components::stream_volume::StreamVolume;
use crate::voice::{CallState, Sharing, VoiceCall};

pub fn bar(call: &Entity<VoiceCall>, stream_volume: &Entity<StreamVolume>, cx: &App) -> Div {
    let state = call.read(cx);
    let live = match state.state() {
        CallState::Live(live) => Some(live),
        _ => None,
    };
    let watching = live.is_some_and(|live| live.watching().is_some());
    let controls = h_flex()
        .gap_2()
        .child(mute_button(call, state.muted()))
        .child(deafen_button(call, state.deafened()))
        .child(share_button(call, live.map(|live| live.sharing())))
        .child(div().w_px().h_6().mx_1().bg(cx.theme().border))
        .child(leave_button(call));
    h_flex()
        .flex_none()
        .h_16()
        .px_4()
        .border_t_1()
        .border_color(cx.theme().border)
        .child(
            div()
                .flex_1()
                .min_w_0()
                .text_xs()
                .text_color(cx.theme().danger)
                .when_some(
                    live.and_then(|live| live.audio_warning()),
                    |this, warning| this.child(warning),
                ),
        )
        .child(controls)
        .child(
            h_flex()
                .flex_1()
                .justify_end()
                .gap_2()
                .when(watching, |this| {
                    this.child(stream_volume.clone())
                        .child(stop_watching_button(call))
                }),
        )
}

fn mute_button(call: &Entity<VoiceCall>, muted: bool) -> Button {
    let call = call.clone();
    Button::new("mute")
        .with_variant(variant(muted))
        .icon(if muted {
            IconName::MicOff
        } else {
            IconName::Mic
        })
        .tooltip(if muted { "Unmute" } else { "Mute" })
        .on_click(move |_, _, cx| call.update(cx, |call, cx| call.toggle_mute(cx)))
}

fn deafen_button(call: &Entity<VoiceCall>, deafened: bool) -> Button {
    let call = call.clone();
    Button::new("deafen")
        .with_variant(variant(deafened))
        .icon(if deafened {
            IconName::HeadphoneOff
        } else {
            IconName::Headphones
        })
        .tooltip(if deafened { "Undeafen" } else { "Deafen" })
        .on_click(move |_, _, cx| call.update(cx, |call, cx| call.toggle_deafen(cx)))
}

fn variant(off: bool) -> ButtonVariant {
    if off {
        ButtonVariant::Danger
    } else {
        ButtonVariant::Secondary
    }
}

/// `sharing` is `None` while the call is not live, which can't share yet.
fn share_button(call: &Entity<VoiceCall>, sharing: Option<Sharing>) -> Div {
    let on = sharing.is_some_and(|sharing| sharing != Sharing::Off);
    let toggle = {
        let call = call.clone();
        Button::new("share-screen")
            .with_variant(if on {
                ButtonVariant::Success
            } else {
                ButtonVariant::Secondary
            })
            .icon(if on {
                IconName::ScreenShareOff
            } else {
                IconName::ScreenShare
            })
            .tooltip(match sharing {
                Some(Sharing::Live) => "Stop sharing",
                Some(Sharing::Starting) => "Cancel sharing",
                _ => "Share screen",
            })
            .disabled(sharing.is_none())
            .on_click(move |_, _, cx| {
                call.update(cx, |call, cx| {
                    if on {
                        call.stop_sharing(cx);
                    } else {
                        call.share(cx);
                    }
                });
            })
    };
    h_flex()
        .child(toggle)
        .child(share_settings_menu::button(call))
}

fn leave_button(call: &Entity<VoiceCall>) -> Button {
    let call = call.clone();
    Button::new("leave-voice")
        .danger()
        .icon(IconName::PhoneOff)
        .tooltip("Disconnect")
        .on_click(move |_, _, cx| call.update(cx, |call, cx| call.leave(cx)))
}

fn stop_watching_button(call: &Entity<VoiceCall>) -> Button {
    let call = call.clone();
    Button::new("stop-watching")
        .ghost()
        .small()
        .icon(IconName::EyeOff)
        .tooltip("Stop watching")
        .on_click(move |_, _, cx| call.update(cx, |call, cx| call.watch(None, cx)))
}
