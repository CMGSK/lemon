//! What each step of signing in shows: the server, then who you are and
//! your password together, then a two-factor code if the account asks for
//! one. Each step fills the sheet and puts one side path under it.

use gpui_kit::assets::IconName;
use gpui_kit::component::StyledExt as _;
use gpui_kit::component::input::Input;
use gpui_kit::*;

use super::field::{group, row};
use super::{LoginView, action, code, notice, server};
use lemon_theme::controls::button;
use lemon_theme::controls::toggle_switch;
use lemon_theme::surface::Tip as _;
use lemon_theme::tokens::Tokens;

/// A step's contents: what goes on the sheet, and the link under it.
pub(super) struct Body {
    pub sheet: Vec<AnyElement>,
    pub below: AnyElement,
}

impl LoginView {
    pub(super) fn sign_in_step(
        &self,
        busy: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Body {
        let server = self.server(busy, true, window, cx);
        let t = Tokens::get(cx);
        let view = cx.entity().downgrade();
        let caps =
            self.password.read(cx).focus_handle(cx).is_focused(window) && window.capslock().on;
        let mut sheet = vec![
            server,
            group(
                [
                    row(
                        IconName::UserRound,
                        &self.username,
                        Input::new(&self.username).disabled(busy),
                        None,
                        window,
                        cx,
                    ),
                    row(
                        IconName::Lock,
                        &self.password,
                        Input::new(&self.password).mask_toggle().disabled(busy),
                        None,
                        window,
                        cx,
                    ),
                ],
                cx,
            )
            .into_any_element(),
        ];
        if caps {
            sheet
                .push(notice::hint(IconName::ArrowBigUp, "Caps Lock is on", cx).into_any_element());
        }
        sheet.extend([
            div()
                .flex()
                .items_center()
                .justify_between()
                .px(px(2.))
                .text_sm()
                .text_color(t.ink_muted)
                .child("Keep me signed in")
                .child(toggle_switch(
                    "login-remember",
                    self.remember_session,
                    cx,
                    move |on, _, cx| {
                        view.update(cx, |this, cx| {
                            this.remember_session = on;
                            cx.notify();
                        })
                        .ok();
                    },
                ))
                .into_any_element(),
            action::primary(
                "login-submit",
                if busy { "Signing in…" } else { "Sign in" },
                busy,
                cx,
            )
            .on_click(cx.listener(|this, _, window, cx| this.submit(window, cx)))
            .into_any_element(),
        ]);
        let instance = self.instance.read(cx).value();
        Body {
            sheet,
            below: action::link("login-forgot", "Forgot your password?", cx)
                .on_click(move |_, _, cx| {
                    cx.open_url(&format!("{}/login", instance.trim().trim_end_matches('/')));
                })
                .into_any_element(),
        }
    }

    pub(super) fn code_step(
        &self,
        busy: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Body {
        let server = self.server(busy, false, window, cx);
        let t = Tokens::get(cx);
        let username = self.username.read(cx).value();
        Body {
            sheet: vec![
                server,
                div()
                    .flex()
                    .flex_col()
                    .gap(px(4.))
                    .child(div().text_lg().font_semibold().child("Two-factor code"))
                    .child(div().text_sm().text_color(t.ink_muted).child(format!(
                        "From your authenticator app for {}. It sends on the last digit.",
                        username.trim()
                    )))
                    .into_any_element(),
                code::boxes(
                    &self.totp_code,
                    Input::new(&self.totp_code).disabled(busy),
                    window,
                    cx,
                )
                .into_any_element(),
                action::primary(
                    "login-verify",
                    if busy { "Verifying…" } else { "Verify" },
                    busy,
                    cx,
                )
                .on_click(cx.listener(|this, _, window, cx| this.submit(window, cx)))
                .into_any_element(),
            ],
            below: action::link("login-switch", "Use a different account", cx)
                .on_click(cx.listener(|this, _, window, cx| this.back(window, cx)))
                .into_any_element(),
        }
    }

    /// The server as a header, or as a field while it's being changed.
    /// Only the first step lets you change it.
    fn server(
        &self,
        busy: bool,
        changeable: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        if self.editing_instance {
            return group(
                [row(
                    IconName::Server,
                    &self.instance,
                    Input::new(&self.instance).disabled(busy),
                    Some(
                        action::segment("login-connect", "Connect", cx)
                            .on_click(
                                cx.listener(|this, _, window, cx| this.commit_instance(window, cx)),
                            )
                            .into_any_element(),
                    ),
                    window,
                    cx,
                )],
                cx,
            )
            .into_any_element();
        }
        let change = changeable.then(|| {
            button::icon_tile("login-change-server", IconName::Pencil, cx)
                .tip("Change server")
                .on_click(cx.listener(|this, _, window, cx| this.edit_instance(window, cx)))
        });
        server::header(&self.host(cx), &self.probe, change, cx).into_any_element()
    }
}
