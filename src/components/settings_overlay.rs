use gpui_kit::assets::IconName;
use gpui_kit::component::{
    ActiveTheme as _, Sizable as _, StyledExt as _,
    button::{Button, ButtonVariants as _},
    h_flex,
};
use gpui_kit::*;

use crate::components::modal_overlay::{self, OverlayCloseRequested};

pub(super) struct SettingsOverlay {
    focus: FocusHandle,
}

impl EventEmitter<OverlayCloseRequested> for SettingsOverlay {}

impl SettingsOverlay {
    pub(super) fn new(focus: FocusHandle) -> Self {
        Self { focus }
    }
}

impl Render for SettingsOverlay {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme();
        let viewport = window.viewport_size();
        let margin = viewport.width.min(viewport.height) * 0.05;
        let backdrop = modal_overlay::backdrop("settings-backdrop", cx);
        let pane = div()
            .id("settings-pane")
            .flex_none()
            .w(viewport.width - margin * 3.)
            .h(viewport.height - margin * 3.)
            .rounded_lg()
            .border_1()
            .border_color(theme.border)
            .bg(theme.background)
            .text_color(theme.foreground)
            .occlude()
            .child(
                h_flex()
                    .h_12()
                    .px_4()
                    .justify_between()
                    .border_b_1()
                    .border_color(theme.border)
                    .child(div().font_semibold().child("Settings"))
                    .child(
                        Button::new("close-settings")
                            .ghost()
                            .small()
                            .icon(IconName::X)
                            .tooltip("Close settings")
                            .accessibility_label("Close settings")
                            .track_focus(&self.focus)
                            .on_click(modal_overlay::dismiss_listener(cx)),
                    ),
            );
        let frame = div()
            .id("settings-overlay")
            .on_key_down(|event: &KeyDownEvent, _, cx| {
                // The close button is the pane's only focusable control.
                if event.keystroke.key == "tab" {
                    cx.stop_propagation();
                }
            });
        modal_overlay::render(frame, backdrop, pane, cx)
    }
}
