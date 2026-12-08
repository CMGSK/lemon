//! Turns noise suppression on the microphone on or off during a call.

use gpui_kit::assets::IconName;
use gpui_kit::component::{
    Selectable as _, Sizable as _,
    button::{Button, ButtonVariants as _},
};
use gpui_kit::*;

use crate::voice::denoise;

#[derive(IntoElement)]
pub struct NoiseSuppressionButton;

impl RenderOnce for NoiseSuppressionButton {
    fn render(self, _: &mut Window, _: &mut App) -> impl IntoElement {
        let on = denoise::active();
        Button::new("noise-suppression")
            .ghost()
            .small()
            .icon(IconName::AudioLines)
            .selected(on)
            .tooltip(if on {
                "Noise suppression on"
            } else {
                "Noise suppression off"
            })
            .on_click(move |_, window, _| {
                denoise::set_active(!on);
                window.refresh();
            })
    }
}
