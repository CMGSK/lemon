use gpui_kit::component::{
    Disableable as _, StyledExt as _,
    alert::Alert,
    button::{Button, ButtonVariants as _},
    checkbox::Checkbox,
    form::{Field, Form},
    input::{Input, InputEvent, InputState},
    v_flex,
};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use crate::api::{self, Authenticated, Client, LoginOutcome, TotpChallenge};
use crate::runtime::spawn_request;

const DEFAULT_INSTANCE: &str = "https://chat.lyly.moe";

pub struct LoginView {
    instance: Entity<InputState>,
    username: Entity<InputState>,
    password: Entity<InputState>,
    totp_code: Entity<InputState>,
    remember_session: bool,
    step: Step,
    error: Option<SharedString>,
    request: Option<Task<()>>,
    _subscriptions: Vec<Subscription>,
}

enum Step {
    Credentials,
    Totp(TotpChallenge),
}

pub struct SignedIn {
    pub auth: Authenticated,
    pub remember_session: bool,
}

impl EventEmitter<SignedIn> for LoginView {}

impl LoginView {
    pub fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let instance = cx.new(|cx| InputState::new(window, cx).default_value(DEFAULT_INSTANCE));
        let username = cx.new(|cx| InputState::new(window, cx).placeholder("Username or email"));
        let password = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder("Password")
                .masked(true)
        });
        let totp_code = cx.new(|cx| InputState::new(window, cx).placeholder("123456"));
        username.update(cx, |input, cx| input.focus(window, cx));

        let _subscriptions = [&instance, &username, &password, &totp_code]
            .into_iter()
            .map(|input| {
                cx.subscribe_in(input, window, |this, _, event: &InputEvent, window, cx| {
                    if matches!(event, InputEvent::PressEnter { .. }) {
                        this.submit(window, cx);
                    }
                })
            })
            .collect();

        Self {
            instance,
            username,
            password,
            totp_code,
            remember_session: true,
            step: Step::Credentials,
            error: None,
            request: None,
            _subscriptions,
        }
    }

    fn submit(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.request.is_some() {
            return;
        }
        self.error = None;
        let request = match &self.step {
            Step::Credentials => {
                let instance = self.instance.read(cx).value();
                let username = self.username.read(cx).value();
                let password = self.password.read(cx).value();
                spawn_request(
                    window,
                    cx,
                    async move {
                        let client = Client::connect(&instance).await?;
                        client.login(&username, &password).await
                    },
                    |this, result, window, cx| match result {
                        Ok(LoginOutcome::LoggedIn(authenticated)) => {
                            this.finish(Ok(authenticated), cx)
                        }
                        Ok(LoginOutcome::TotpRequired(challenge)) => {
                            this.request = None;
                            this.step = Step::Totp(challenge);
                            this.totp_code
                                .update(cx, |input, cx| input.focus(window, cx));
                            cx.notify();
                        }
                        Err(error) => this.finish(Err(error), cx),
                    },
                )
            }
            Step::Totp(challenge) => {
                let challenge = challenge.clone();
                let code = self.totp_code.read(cx).value();
                spawn_request(
                    window,
                    cx,
                    async move { challenge.verify(code.trim()).await },
                    |this, result, _, cx| this.finish(result, cx),
                )
            }
        };
        self.request = Some(request);
        cx.notify();
    }

    fn finish(&mut self, result: api::Result<Authenticated>, cx: &mut Context<Self>) {
        self.request = None;
        match result {
            Ok(auth) => cx.emit(SignedIn {
                auth,
                remember_session: self.remember_session,
            }),
            Err(error) => self.error = Some(error.to_string().into()),
        }
        cx.notify();
    }

    pub fn show_error(&mut self, error: SharedString, cx: &mut Context<Self>) {
        self.error = Some(error);
        cx.notify();
    }

    fn back(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.step = Step::Credentials;
        self.error = None;
        self.request = None;
        self.password
            .update(cx, |input, cx| input.focus(window, cx));
        cx.notify();
    }

    fn form(&self) -> Form {
        match self.step {
            Step::Credentials => Form::new()
                .child(
                    Field::new()
                        .label("Instance")
                        .child(Input::new(&self.instance)),
                )
                .child(
                    Field::new()
                        .label("Username")
                        .child(Input::new(&self.username)),
                )
                .child(
                    Field::new()
                        .label("Password")
                        .child(Input::new(&self.password)),
                ),
            Step::Totp(_) => Form::new().child(
                Field::new()
                    .label("Code from your authenticator app")
                    .child(Input::new(&self.totp_code)),
            ),
        }
    }
}

impl Render for LoginView {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let busy = self.request.is_some();
        let two_factor = matches!(self.step, Step::Totp(_));

        v_flex().size_full().items_center().justify_center().child(
            v_flex()
                .w(px(360.))
                .gap_4()
                .child(div().text_xl().font_semibold().child(if two_factor {
                    "Two-factor authentication"
                } else {
                    "Sign in to Fluxer"
                }))
                .when_some(self.error.clone(), |this, error| {
                    this.child(Alert::error("login-error", error))
                })
                .child(self.form())
                .when(!two_factor, |this| {
                    this.child(
                        Checkbox::new("remember-session")
                            .label("Keep me signed in")
                            .checked(self.remember_session)
                            .disabled(busy)
                            .on_click(cx.listener(|this, checked, _, cx| {
                                this.remember_session = *checked;
                                cx.notify();
                            })),
                    )
                })
                .child(
                    Button::new("submit")
                        .primary()
                        .label(if two_factor { "Verify" } else { "Sign in" })
                        .loading(busy)
                        .disabled(busy)
                        .on_click(cx.listener(|this, _, window, cx| this.submit(window, cx))),
                )
                .when(two_factor, |this| {
                    this.child(
                        Button::new("back")
                            .ghost()
                            .label("Use a different account")
                            .on_click(cx.listener(|this, _, window, cx| this.back(window, cx))),
                    )
                }),
        )
    }
}
