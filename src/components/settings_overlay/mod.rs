mod account;
mod appearance;
mod links;
mod slider_field;
mod voice;

use gpui_kit::assets::IconName;
use gpui_kit::component::{
    ActiveTheme as _, FocusTrapElement as _, Sizable as _, StyledExt as _,
    button::{Button, ButtonVariants as _},
    h_flex,
    setting::{SettingSection, Settings},
};
use gpui_kit::*;

use crate::components::chat::Author;
use crate::components::modal_overlay::{self, OverlayCloseRequested};
use crate::components::sign_out_button::SignOutButton;
use crate::settings::AppSettings;

/// Keeps wide controls lined up.
const FIELD_WIDTH: Pixels = px(280.);

pub(super) struct SettingsOverlay {
    focus: FocusHandle,
    user: Author,
    sign_out: Entity<SignOutButton>,
    _settings: Subscription,
}

impl EventEmitter<OverlayCloseRequested> for SettingsOverlay {}

impl SettingsOverlay {
    pub(super) fn new(
        focus: FocusHandle,
        user: Author,
        sign_out: Entity<SignOutButton>,
        cx: &mut Context<Self>,
    ) -> Self {
        Self {
            focus,
            user,
            sign_out,
            _settings: cx.observe_global::<AppSettings>(|_, cx| cx.notify()),
        }
    }

    fn settings(&self, window: &mut Window, cx: &mut App) -> Settings {
        Settings::new("settings")
            .section(
                SettingSection::new("Your Account")
                    .page(account::page(self.user.clone(), self.sign_out.clone())),
            )
            .section(
                SettingSection::new("App Settings")
                    .page(appearance::page())
                    .page(voice::page(window, cx))
                    .page(links::page(cx)),
            )
    }
}

impl Render for SettingsOverlay {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let settings = self.settings(window, cx);
        let theme = cx.theme();
        let viewport = window.viewport_size();
        let margin = viewport.width.min(viewport.height) * 0.05;
        let backdrop = modal_overlay::backdrop("settings-backdrop", cx);
        let pane = div()
            .id("settings-pane")
            .flex_none()
            .flex()
            .flex_col()
            .w(viewport.width - margin * 3.)
            .h(viewport.height - margin * 3.)
            .rounded_lg()
            .overflow_hidden()
            .border_1()
            .border_color(theme.border)
            .bg(theme.background)
            .text_color(theme.foreground)
            .occlude()
            .tab_stop(false)
            .child(
                h_flex()
                    .h_12()
                    .flex_none()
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
                            .on_click(modal_overlay::dismiss_listener(cx)),
                    ),
            )
            .child(div().flex_1().min_h_0().child(settings))
            .focus_trap("settings-pane", &self.focus);
        let frame = div().id("settings-overlay");
        modal_overlay::render(frame, backdrop, pane, cx)
    }
}
