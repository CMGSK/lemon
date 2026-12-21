use gpui_kit::assets::IconName;
use gpui_kit::component::menu::{ContextMenu, ContextMenuExt as _};
use gpui_kit::{App, Context, Div, Entity, Stateful};

use super::style::{card, row};
use crate::voice::{CallState, VoiceCall};
use lemon_voice::ParticipantIdentity;

pub(in crate::components) fn stream_menu(
    element: Stateful<Div>,
    call: &Entity<VoiceCall>,
    streamer: &ParticipantIdentity,
) -> ContextMenu<Stateful<Div>> {
    let call = call.downgrade();
    let streamer = streamer.clone();
    element.context_menu(move |menu, _, cx| {
        let Some(audio) = call.upgrade().and_then(|call| {
            let call = call.read(cx);
            is_watching(call, &streamer)
                .then(|| call.stream_audio())
                .flatten()
        }) else {
            return menu;
        };
        let call = call.clone();
        let streamer = streamer.clone();
        let run = move |cx: &mut App, action: fn(&mut VoiceCall, &mut Context<VoiceCall>)| {
            call.update(cx, |call, cx| {
                if is_watching(call, &streamer) {
                    action(call, cx);
                }
            })
            .ok();
        };
        let stop = run.clone();
        let mute = if audio.muted {
            row("Unmute", IconName::Volume2)
        } else {
            row("Mute", IconName::VolumeX)
        };
        card(menu)
            .item(
                row("Stop watching", IconName::ScreenShareOff).on_click(move |_, _, cx| {
                    stop(cx, |call, cx| call.watch(None, cx));
                }),
            )
            .item(mute.on_click(move |_, _, cx| {
                run(cx, VoiceCall::toggle_stream_mute);
            }))
    })
}

fn is_watching(call: &VoiceCall, streamer: &ParticipantIdentity) -> bool {
    matches!(call.state(), CallState::Live(live)
        if live.watching().is_some_and(|watching| &watching.streamer == streamer))
}
