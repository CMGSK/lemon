use gpui_kit::assets::IconName;
use gpui_kit::component::v_flex;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use crate::design::button;
use crate::design::tokens::Tokens;

pub(crate) struct SignOutRequested;

pub(crate) struct SignOutButton {
    focus: FocusHandle,
    pending: bool,
    error: Option<String>,
}

impl EventEmitter<SignOutRequested> for SignOutButton {}

impl Focusable for SignOutButton {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl SignOutButton {
    pub(crate) fn new(cx: &App) -> Self {
        Self {
            focus: cx.focus_handle(),
            pending: false,
            error: None,
        }
    }

    pub(crate) fn show_error(&mut self, error: String, cx: &mut Context<Self>) {
        self.pending = false;
        self.error = Some(error);
        cx.notify();
    }
}

impl Render for SignOutButton {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let danger = Tokens::get(cx).danger;
        let label = if self.pending {
            "Signing out…"
        } else {
            "Sign out"
        };
        v_flex()
            .items_end()
            .gap_1()
            .child(
                button::tinted_with_icon("settings-sign-out", IconName::LogOut, label, danger, cx)
                    .track_focus(&self.focus)
                    .h(px(32.))
                    .px(px(12.))
                    .text_size(px(13.))
                    .when(self.pending, |button| button.opacity(0.55))
                    .when(!self.pending, |button| {
                        button.on_click(cx.listener(|this, _, _, cx| {
                            if !this.pending {
                                this.pending = true;
                                this.error = None;
                                cx.emit(SignOutRequested);
                                cx.notify();
                            }
                        }))
                    }),
            )
            .children(
                self.error
                    .as_ref()
                    .map(|error| div().text_xs().text_color(danger).child(error.clone())),
            )
    }
}
