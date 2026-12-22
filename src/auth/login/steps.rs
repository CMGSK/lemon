use gpui_kit::assets::IconName;
use gpui_kit::component::StyledExt as _;
use gpui_kit::component::input::Input;
use gpui_kit::*;

use super::field::{group, row};
use super::{LoginView, action, code, server};
use lemon_components::button::{Button, IconButton};
use lemon_components::choice::Switch;
use lemon_components::control::Tone;
use lemon_components::feedback::Note;
use lemon_theme::tokens::{TextSize, Tokens};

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
            sheet.push(
                Note::new("Caps Lock is on")
                    .tone(Tone::Idle)
                    .icon(IconName::ArrowBigUp)
                    .into_any_element(),
            );
        }
        sheet.extend([
            div()
                .flex()
                .items_center()
                .justify_between()
                .px(px(2.))
                .text_size(TextSize::Label)
                .text_color(t.ink_muted)
                .child("Keep me signed in")
                .child(
                    Switch::new("login-remember", "Keep me signed in", self.remember_session)
                        .on_toggle(move |on, _, cx| {
                            view.update(cx, |this, cx| {
                                this.remember_session = on;
                                cx.notify();
                            })
                            .ok();
                        }),
                )
                .into_any_element(),
            action::submit("login-submit", "Sign in", busy)
                .on_click(cx.listener(|this, _, window, cx| this.submit(window, cx)))
                .into_any_element(),
        ]);
        let page = fluxer_client::login_page(&self.instance.read(cx).value());
        Body {
            sheet,
            below: action::below(
                Button::new("login-forgot", "Forgot your password?")
                    .disabled(page.is_none())
                    .on_click(move |_, _, cx| {
                        if let Some(page) = &page {
                            cx.open_url(page.as_str());
                        }
                    }),
            ),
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
                    .child(
                        div()
                            .text_size(TextSize::Heading)
                            .font_semibold()
                            .child("Two-factor code"),
                    )
                    .child(
                        div()
                            .text_size(TextSize::Label)
                            .text_color(t.ink_muted)
                            .child(format!(
                                "From your authenticator app for {}. It sends on the last digit.",
                                username.trim()
                            )),
                    )
                    .into_any_element(),
                code::boxes(
                    &self.totp_code,
                    Input::new(&self.totp_code).disabled(busy),
                    window,
                    cx,
                )
                .into_any_element(),
                action::submit("login-verify", "Verify", busy)
                    .on_click(cx.listener(|this, _, window, cx| this.submit(window, cx)))
                    .into_any_element(),
            ],
            below: action::below(
                Button::new("login-switch", "Use a different account")
                    .on_click(cx.listener(|this, _, window, cx| this.back(window, cx))),
            ),
        }
    }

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
                        Button::new("login-connect", "Connect")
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
            IconButton::new("login-change-server", IconName::Pencil, "Change server")
                .on_click(cx.listener(|this, _, window, cx| this.edit_instance(window, cx)))
        });
        server::header(&self.host(cx), &self.probe, change, cx).into_any_element()
    }
}
