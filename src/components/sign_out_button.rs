use gpui_kit::assets::IconName;
use gpui_kit::component::{Icon, h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use crate::design::tokens::{Radius, Tokens};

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
        let t = Tokens::get(cx);
        let danger = t.danger;
        let label = if self.pending {
            "Signing out…"
        } else {
            "Sign out"
        };
        v_flex()
            .gap_1()
            .child(
                h_flex()
                    .id("settings-sign-out")
                    .track_focus(&self.focus)
                    .h(px(34.))
                    .px(px(10.))
                    .gap(px(10.))
                    .items_center()
                    .rounded(t.radius(Radius::Control))
                    .text_size(px(13.5))
                    .text_color(danger)
                    .child(Icon::new(IconName::LogOut).size(px(15.)).flex_none())
                    .child(label)
                    .when(self.pending, |row| row.opacity(0.55))
                    .when(!self.pending, |row| {
                        row.cursor_pointer()
                            .hover(move |s| s.bg(danger.opacity(0.1)))
                            .on_click(cx.listener(|this, _, _, cx| {
                                if !this.pending {
                                    this.pending = true;
                                    this.error = None;
                                    cx.emit(SignOutRequested);
                                    cx.notify();
                                }
                            }))
                    }),
            )
            .children(self.error.as_ref().map(|error| {
                div()
                    .px(px(10.))
                    .text_xs()
                    .text_color(danger)
                    .child(error.clone())
            }))
    }
}
