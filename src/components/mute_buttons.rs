use gpui_kit::assets::IconName;
use gpui_kit::component::{
    Sizable as _,
    button::{Button, ButtonVariants as _},
    h_flex,
};
use gpui_kit::*;

use crate::voice::VoiceCall;

#[derive(IntoElement)]
pub struct MuteButtons {
    call: Entity<VoiceCall>,
}

impl MuteButtons {
    pub fn new(call: Entity<VoiceCall>) -> Self {
        Self { call }
    }
}

impl RenderOnce for MuteButtons {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        let call = self.call.read(cx);
        let mute_icon = match call.muted() {
            true => IconName::MicOff,
            false => IconName::Mic,
        };
        let deafen_icon = match call.deafened() {
            true => IconName::HeadphoneOff,
            false => IconName::Headphones,
        };
        let (mute, deafen) = (self.call.clone(), self.call);
        h_flex()
            .gap_1()
            .child(
                Button::new("mute")
                    .ghost()
                    .small()
                    .icon(mute_icon)
                    .on_click(move |_, _, cx| mute.update(cx, |call, cx| call.toggle_mute(cx))),
            )
            .child(
                Button::new("deafen")
                    .ghost()
                    .small()
                    .icon(deafen_icon)
                    .on_click(move |_, _, cx| {
                        deafen.update(cx, |call, cx| call.toggle_deafen(cx));
                    }),
            )
    }
}
