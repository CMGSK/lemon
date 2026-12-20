//! Signing in: a sheet on the left, and a big dithered lemon on the right
//! that the pointer lights. The sheet shows the server, then asks who you
//! are and your password together, then a two-factor code when the account
//! wants one. Signing in lights the lemon head-on, and `reveal` breaks it
//! apart over the app.

mod action;
mod code;
mod dither;
mod field;
mod light;
mod notice;
mod probe;
mod reveal;
mod server;
mod shading;
mod splash;
mod stage;
mod steps;

use std::cell::RefCell;
use std::f32::consts::TAU;
use std::rc::Rc;
use std::time::{Duration, Instant};

use gpui_kit::assets::IconName;
use gpui_kit::component::input::{InputEvent, InputState};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

pub use reveal::{Reveal, Revealed};
pub use splash::splash;
pub use stage::release_stage;

use super::modal_overlay::Entrance;
use crate::api::{self, Authenticated, Client, LoginOutcome, TotpChallenge};
use crate::design::brand;
use crate::design::surface::sheet;
use crate::design::tokens::{GUTTER, Tokens};
use crate::runtime::spawn_request;
use light::Light;
use probe::Probe;
use shading::Lemon;
use stage::{Lamp, stage};
use steps::Body;

const DEFAULT_INSTANCE: &str = "https://chat.lyly.moe";
const ENTRANCE: Duration = Duration::from_millis(280);
const SHAKE: Duration = Duration::from_millis(420);
/// How long the sheet takes to fade while the light swings to the front,
/// before the app takes over.
const LEAVE: Duration = Duration::from_millis(260);
const PANE_WIDTH: f32 = 460.;
const FORM_WIDTH: f32 = 360.;

pub struct LoginView {
    instance: Entity<InputState>,
    username: Entity<InputState>,
    password: Entity<InputState>,
    totp_code: Entity<InputState>,
    remember_session: bool,
    step: Step,
    error: Option<SharedString>,
    request: Option<Task<()>>,
    /// The server shows as an editable field instead of a chip.
    editing_instance: bool,
    probe: Probe,
    probing: Option<Task<()>>,
    light: Rc<RefCell<Light>>,
    entrance: Entrance,
    /// Bumped on every failure so the form shakes once more.
    shakes: usize,
    /// Signed in, and fading out since then.
    leaving: Option<Instant>,
    _subscriptions: Vec<Subscription>,
}

enum Step {
    SignIn,
    Code(TotpChallenge),
}

pub struct SignedIn {
    pub auth: Authenticated,
    pub remember_session: bool,
}

impl EventEmitter<SignedIn> for LoginView {}

impl LoginView {
    pub fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let instance = cx.new(|cx| {
            InputState::new(window, cx)
                .default_value(DEFAULT_INSTANCE)
                .placeholder("chat.example.com")
        });
        let username = cx.new(|cx| InputState::new(window, cx).placeholder("Username or email"));
        let password = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder("Password")
                .masked(true)
        });
        let totp_code =
            cx.new(|cx| InputState::new(window, cx).validate(|text, _| code::plausible(text)));
        username.update(cx, |input, cx| input.focus(window, cx));

        let _subscriptions = vec![
            cx.subscribe_in(
                &instance,
                window,
                |this, _, event: &InputEvent, window, cx| match event {
                    InputEvent::PressEnter { .. } => this.commit_instance(window, cx),
                    InputEvent::Focus | InputEvent::Blur => cx.notify(),
                    InputEvent::Change => {}
                },
            ),
            cx.subscribe_in(
                &username,
                window,
                |this, input, event: &InputEvent, window, cx| {
                    // Enter with no password yet moves on to it.
                    if matches!(event, InputEvent::PressEnter { .. })
                        && this.password.read(cx).value().is_empty()
                    {
                        this.password
                            .update(cx, |input, cx| input.focus(window, cx));
                        return;
                    }
                    Self::on_input(this, input, event, window, cx);
                },
            ),
            cx.subscribe_in(&password, window, Self::on_input),
            cx.subscribe_in(
                &totp_code,
                window,
                |this, input, event: &InputEvent, window, cx| {
                    if matches!(event, InputEvent::Change)
                        && code::digits(&input.read(cx).value()).len() == code::DIGITS
                    {
                        this.submit(window, cx);
                    }
                    Self::on_input(this, input, event, window, cx);
                },
            ),
        ];

        let mut view = Self {
            instance,
            username,
            password,
            totp_code,
            remember_session: true,
            step: Step::SignIn,
            error: None,
            request: None,
            editing_instance: false,
            probe: Probe::Checking,
            probing: None,
            light: Rc::new(RefCell::new(Light::default())),
            entrance: Entrance::new(ENTRANCE),
            shakes: 0,
            leaving: None,
            _subscriptions,
        };
        view.check_server(window, cx);
        view
    }

    fn on_input(
        &mut self,
        _: &Entity<InputState>,
        event: &InputEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match event {
            InputEvent::PressEnter { .. } => self.submit(window, cx),
            InputEvent::Focus | InputEvent::Blur | InputEvent::Change => cx.notify(),
        }
    }

    pub fn show_error(&mut self, error: SharedString, cx: &mut Context<Self>) {
        self.error = Some(error);
        cx.notify();
    }

    /// Connects to the chosen server in the background, to show whether it
    /// answers and how it is branded, and to have a client ready for
    /// signing in.
    fn check_server(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let instance = self.instance.read(cx).value();
        self.probe = Probe::Checking;
        self.probing = Some(spawn_request(
            window,
            cx,
            async move {
                let started = Instant::now();
                let client = Client::connect(&instance).await?;
                let latency = started.elapsed();
                Ok((client, latency))
            },
            |this, result, _, cx| {
                this.probe = match result {
                    Ok((client, latency)) => Probe::Online { client, latency },
                    Err(_) => {
                        tracing::warn!("Could not reach sign-in server");
                        Probe::Unreachable
                    }
                };
                this.probing = None;
                cx.notify();
            },
        ));
        cx.notify();
    }

    fn submit(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.request.is_some() {
            return;
        }
        self.error = None;
        match &self.step {
            Step::SignIn => {
                let username = self.username.read(cx).value();
                let password = self.password.read(cx).value();
                if username.trim().is_empty() {
                    focus(&self.username, window, cx);
                    return self.fail("Enter your username or email.".into(), cx);
                }
                if password.is_empty() {
                    focus(&self.password, window, cx);
                    return self.fail("Enter your password.".into(), cx);
                }
                if self.editing_instance {
                    self.editing_instance = false;
                    self.check_server(window, cx);
                }
                let instance = self.instance.read(cx).value();
                let ready = self.probe.client();
                self.request = Some(spawn_request(
                    window,
                    cx,
                    async move {
                        let client = match ready {
                            Some(client) => client,
                            None => Client::connect(&instance).await?,
                        };
                        client.login(&username, &password).await
                    },
                    |this, result, window, cx| match result {
                        Ok(LoginOutcome::LoggedIn(authenticated)) => {
                            this.finish(Ok(authenticated), window, cx)
                        }
                        Ok(LoginOutcome::TotpRequired(challenge)) => {
                            this.request = None;
                            this.enter(Step::Code(challenge));
                            focus(&this.totp_code, window, cx);
                            cx.notify();
                        }
                        Err(error) => this.finish(Err(error), window, cx),
                    },
                ));
            }
            Step::Code(challenge) => {
                let challenge = challenge.clone();
                let code = code::digits(&self.totp_code.read(cx).value());
                if code.len() < code::DIGITS {
                    return self.fail("Enter all six digits.".into(), cx);
                }
                self.request = Some(spawn_request(
                    window,
                    cx,
                    async move { challenge.verify(&code).await },
                    |this, result, window, cx| this.finish(result, window, cx),
                ));
            }
        }
        cx.notify();
    }

    fn finish(
        &mut self,
        result: api::Result<Authenticated>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.request = None;
        match result {
            Ok(auth) => self.leave(
                SignedIn {
                    auth,
                    remember_session: self.remember_session,
                },
                window,
                cx,
            ),
            Err(error) => {
                tracing::warn!(
                    two_factor = matches!(self.step, Step::Code(_)),
                    "Sign-in failed"
                );
                if matches!(error, api::Error::NotAnInstance { .. }) {
                    self.probe = Probe::Unreachable;
                    self.enter(Step::SignIn);
                    self.edit_instance(window, cx);
                } else if matches!(self.step, Step::Code(_)) {
                    clear(&self.totp_code, window, cx);
                }
                self.fail(error.to_string().into(), cx);
            }
        }
        cx.notify();
    }

    /// Fades the sheet while the light swings round to face the lemon, then
    /// hands over. With motion reduced it hands over at once.
    fn leave(&mut self, signed_in: SignedIn, window: &mut Window, cx: &mut Context<Self>) {
        if cx.reduce_motion() {
            return cx.emit(signed_in);
        }
        self.leaving = Some(Instant::now());
        let extent = window.viewport_size();
        let front =
            Lemon::framed((0., 0.), (extent.width.into(), extent.height.into()), None).center();
        self.light.borrow_mut().aim(front, true);
        // Holding the task keeps the form busy until the hand-over.
        self.request = Some(cx.spawn_in(window, async move |this, cx| {
            cx.background_executor().timer(LEAVE).await;
            this.update(cx, |_, cx| cx.emit(signed_in)).ok();
        }));
    }

    fn fail(&mut self, error: SharedString, cx: &mut Context<Self>) {
        self.error = Some(error);
        self.shakes += 1;
        cx.notify();
    }

    fn enter(&mut self, step: Step) {
        self.step = step;
        self.entrance = Entrance::new(ENTRANCE);
    }

    /// Goes back to signing in as someone else, dropping the pending code
    /// and the password that led to it.
    fn back(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.enter(Step::SignIn);
        self.error = None;
        self.request = None;
        clear(&self.totp_code, window, cx);
        clear(&self.password, window, cx);
        focus(&self.username, window, cx);
        cx.notify();
    }

    fn edit_instance(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.editing_instance = true;
        focus(&self.instance, window, cx);
        cx.notify();
    }

    fn commit_instance(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.editing_instance = false;
        self.check_server(window, cx);
        focus(&self.username, window, cx);
    }

    fn host(&self, cx: &App) -> SharedString {
        server::host(&self.instance.read(cx).value())
            .to_owned()
            .into()
    }

    /// Lights the lemon from the pointer without re-rendering the login form;
    /// the stage canvas steps the spring directly each animation frame.
    fn follow(&mut self, pointer: Point<Pixels>, window: &mut Window, cx: &mut Context<Self>) {
        if self.leaving.is_some() {
            return;
        }
        let target = (f32::from(pointer.x), f32::from(pointer.y));
        let reduced = cx.reduce_motion();
        self.light.borrow_mut().aim(target, !reduced);
        if reduced {
            window.refresh();
        }
    }

    fn pulse(&mut self, pointer: Point<Pixels>, window: &mut Window, cx: &mut Context<Self>) {
        if self.leaving.is_some() {
            return;
        }
        let target = (f32::from(pointer.x), f32::from(pointer.y));
        let reduced = cx.reduce_motion();
        self.light.borrow_mut().pulse(target, !reduced);
        if reduced {
            window.refresh();
        }
    }
}

fn clear<V>(input: &Entity<InputState>, window: &mut Window, cx: &mut Context<V>) {
    input.update(cx, |input, cx| input.set_value("", window, cx));
}

fn focus<V>(input: &Entity<InputState>, window: &mut Window, cx: &mut Context<V>) {
    input.update(cx, |input, cx| input.focus(window, cx));
}

impl Render for LoginView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let busy = self.request.is_some();
        let entered = self.entrance.progress(window, cx);
        // 1 while the sheet is up, falling to 0 as it leaves.
        let shown = self.leaving.map_or(entered, |since| {
            window.request_animation_frame();
            1. - (since.elapsed().as_secs_f32() / LEAVE.as_secs_f32()).min(1.)
        });
        let Body { sheet: rows, below } = match self.step {
            Step::SignIn => self.sign_in_step(busy, window, cx),
            Step::Code(_) => self.code_step(busy, window, cx),
        };
        let t = Tokens::get(cx);
        let (ink, muted, window_bg) = (t.ink, t.ink_muted, t.window);
        let brand_header = div()
            .flex()
            .items_center()
            .gap(px(10.))
            .child(brand::mark(28., 9., IconName::Citrus, cx))
            .child(
                div()
                    .text_size(px(15.))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(ink)
                    .child("Lemon"),
            );
        let intro = matches!(self.step, Step::SignIn).then(|| {
            div()
                .flex()
                .flex_col()
                .gap(px(4.))
                .mb(px(6.))
                .child(
                    div()
                        .text_size(px(24.))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(ink)
                        .child("Welcome back"),
                )
                .child(
                    div()
                        .text_size(px(13.5))
                        .text_color(muted)
                        .child("Sign in to your server to continue."),
                )
        });
        let form = div()
            .relative()
            .flex()
            .flex_col()
            .gap(px(14.))
            .w_full()
            .max_w(px(FORM_WIDTH))
            .children(intro)
            .when_some(self.error.clone(), |form, error| {
                form.child(notice::notice(error, cx))
            })
            .children(rows)
            .child(div().mt(px(2.)).flex().justify_center().child(below));
        // A fresh id per failure restarts the shake.
        let form = if self.shakes == 0 {
            form.into_any_element()
        } else {
            form.with_animation(
                ("login-shake", self.shakes),
                Animation::new(SHAKE),
                |form, delta| form.left(px((delta * TAU * 3.).sin() * (1. - delta) * 8.)),
            )
            .into_any_element()
        };
        let pane = sheet(cx)
            .relative()
            .flex()
            .flex_col()
            .w(px(PANE_WIDTH))
            .max_w_full()
            .h_full()
            .opacity(shown)
            .left(px((entered - shown) * -20.))
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .child(
                div()
                    .id("login-scroll")
                    .flex_1()
                    .min_h_0()
                    .overflow_y_scroll()
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .min_h_full()
                            .px(px(36.))
                            .py(px(28.))
                            .child(brand_header)
                            .child(
                                div()
                                    .flex_1()
                                    .flex()
                                    .flex_col()
                                    .items_center()
                                    .justify_center()
                                    .py(px(32.))
                                    .top(px((1. - entered) * 10.))
                                    .child(form),
                            ),
                    ),
            );

        div()
            .relative()
            .size_full()
            .bg(window_bg)
            .on_mouse_move(cx.listener(|this, event: &MouseMoveEvent, window, cx| {
                this.follow(event.position, window, cx);
            }))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, event: &MouseDownEvent, window, cx| {
                    this.pulse(event.position, window, cx);
                }),
            )
            .on_modifiers_changed(cx.listener(|_, _: &ModifiersChangedEvent, _, cx| cx.notify()))
            .child(stage(Lamp::Pointer(self.light.clone()), cx))
            .child(div().absolute().inset_0().flex().p(px(GUTTER)).child(pane))
    }
}
