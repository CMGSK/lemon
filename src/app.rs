use gpui_kit::component::window_corner_radii;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use tokio::task::JoinHandle;

use crate::api::{Authenticated, Session};
use crate::auth::{Sessions, Startup};
use crate::components::emoji_text::copy_when_unfocused;
use crate::components::login::{self, LoginView, Reveal, Revealed, SignedIn};
use crate::components::main_view::MainView;
use crate::components::perf_hud::PerfHud;
use crate::components::sign_out_button::{SignOutButton, SignOutRequested};
use crate::design::tokens::Tokens;
use crate::design::window_chrome::drag_region;
use crate::logging::LogLevel;
use crate::runtime::{RUNTIME, spawn_request};
use crate::settings::AppSettings;
use crate::store::Store;

pub struct Lemon {
    screen: Screen,
    sessions: Option<Sessions>,
    remembering: Option<JoinHandle<()>>,
    signing_out: Option<Task<()>>,
    perf_hud: Option<Entity<PerfHud>>,
    /// When the lemon began dissolving into the main view, after signing in.
    reveal: Option<(Entity<Reveal>, Subscription)>,
    _subscriptions: [Subscription; 2],
}

enum Screen {
    Starting {
        _task: Task<()>,
    },
    Login {
        view: Entity<LoginView>,
        _signed_in: Subscription,
    },
    Main {
        view: Entity<MainView>,
        _sign_out: Subscription,
    },
}

impl Lemon {
    pub fn new(
        window: &mut Window,
        cx: &mut Context<Self>,
        log_override: Option<LogLevel>,
    ) -> Self {
        let startup = spawn_request(
            window,
            cx,
            async move {
                let store = Store::open().await;
                let settings = AppSettings::load(store.as_ref().ok().cloned(), log_override).await;
                let store = store
                    .inspect_err(|error| {
                        tracing::warn!(%error, "couldn't open preferences database; using defaults");
                    })
                    .ok();
                tracing::info!("Lemon settings loaded");
                Ok((store, settings))
            },
            |this, result, window, cx| match result {
                Ok((store, settings)) => {
                    settings.install(cx);
                    this.restore_session(Sessions::new(store), window, cx);
                }
                Err(error) => {
                    tracing::warn!(%error, "startup task failed; showing sign-in");
                    this.show_login(Some(error.to_string()), window, cx);
                }
            },
        );
        let settings_sub = cx.observe_global_in::<AppSettings>(window, |this, window, cx| {
            this.sync_perf_hud(window, cx);
        });
        let unfocused_copy = copy_when_unfocused(window, cx);
        Self {
            screen: Screen::Starting { _task: startup },
            sessions: None,
            remembering: None,
            signing_out: None,
            perf_hud: None,
            reveal: None,
            _subscriptions: [settings_sub, unfocused_copy],
        }
    }

    fn sync_perf_hud(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let show = AppSettings::get(cx).metrics;
        match (show, self.perf_hud.is_some()) {
            (true, false) => {
                self.perf_hud = Some(cx.new(|cx| PerfHud::new(window, cx)));
                cx.notify();
            }
            (false, true) => {
                self.perf_hud = None;
                cx.notify();
            }
            _ => {}
        }
    }

    fn restore_session(&mut self, sessions: Sessions, window: &mut Window, cx: &mut Context<Self>) {
        self.sessions = Some(sessions.clone());
        let task = spawn_request(
            window,
            cx,
            async move { Ok(sessions.restore().await) },
            |this, result, window, cx| match result {
                Ok(Startup::SignedIn(auth)) => this.show_main(&auth, window, cx),
                Ok(Startup::SignIn { notice }) => this.show_login(notice, window, cx),
                Err(error) => {
                    tracing::warn!(%error, "session restore failed; showing sign-in");
                    this.show_login(Some(error.to_string()), window, cx);
                }
            },
        );
        self.screen = Screen::Starting { _task: task };
    }

    fn show_login(&mut self, notice: Option<String>, window: &mut Window, cx: &mut Context<Self>) {
        let view = cx.new(|cx| LoginView::new(window, cx));
        if let Some(notice) = notice {
            view.update(cx, |view, cx| view.show_error(notice.into(), cx));
        }
        let signed_in = cx.subscribe_in(&view, window, Self::signed_in);
        self.screen = Screen::Login {
            view,
            _signed_in: signed_in,
        };
        cx.notify();
    }

    fn show_main(&mut self, auth: &Authenticated, window: &mut Window, cx: &mut Context<Self>) {
        let button = cx.new(|cx| SignOutButton::new(cx));
        let session = auth.session.clone();
        let sign_out = cx.subscribe_in(
            &button,
            window,
            move |this, button, _: &SignOutRequested, window, cx| {
                this.sign_out(button.clone(), session.clone(), window, cx);
            },
        );
        self.screen = Screen::Main {
            view: cx.new(|cx| MainView::new(auth, button, window, cx)),
            _sign_out: sign_out,
        };
        cx.notify();
    }

    fn signed_in(
        &mut self,
        _: &Entity<LoginView>,
        signed_in: &SignedIn,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if signed_in.remember_session
            && let Some(sessions) = self.sessions.clone()
        {
            let session = signed_in.auth.session.clone();
            self.remembering =
                Some(RUNTIME.spawn(async move { sessions.remember(&session).await }));
        }
        if !cx.reduce_motion() {
            let reveal = cx.new(|_| Reveal::new());
            let done = cx.subscribe(&reveal, |this, _, _: &Revealed, cx| {
                this.reveal = None;
                cx.notify();
            });
            self.reveal = Some((reveal, done));
        }
        self.show_main(&signed_in.auth, window, cx);
    }

    fn sign_out(
        &mut self,
        button: Entity<SignOutButton>,
        session: Session,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let remembering = self.remembering.take();
        let sessions = self.sessions.clone();
        let task = RUNTIME.spawn(async move {
            // A save started at sign-in must finish before deleting the token.
            if let Some(remembering) = remembering {
                let _ = remembering.await;
            }
            if let Some(sessions) = sessions {
                sessions
                    .forget(session.instance(), session.token())
                    .await
                    .map_err(|error| format!("Couldn't remove your saved session: {error}"))?;
            }
            let notice = session.logout().await.err().map(|error| {
                format!(
                    "Signed out on this device, but couldn't revoke the server session: {error}"
                )
            });
            Ok(notice)
        });
        self.signing_out = Some(cx.spawn_in(window, async move |this, cx| {
            let result = task
                .await
                .unwrap_or_else(|error| Err(format!("Couldn't sign out: {error}")));
            this.update_in(cx, |this, window, cx| {
                this.signing_out = None;
                match result {
                    Ok(notice) => this.show_login(notice, window, cx),
                    Err(error) => button.update(cx, |button, cx| button.show_error(error, cx)),
                }
            })
            .ok();
        }));
    }
}

impl Render for Lemon {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if matches!(self.screen, Screen::Main { .. }) && self.reveal.is_none() {
            login::release_stage(window, cx);
        }
        let t = Tokens::get(cx);
        let radii = window_corner_radii(window, cx);
        // The main screen's own headers drag the window.
        let (content, framed) = match &self.screen {
            Screen::Starting { .. } => (login::splash(cx).into_any_element(), true),
            Screen::Login { view, .. } => (view.clone().into_any_element(), true),
            Screen::Main { view, .. } => (view.clone().into_any_element(), false),
        };
        div()
            .relative()
            .size_full()
            .overflow_hidden()
            .rounded_tl(radii.top_left)
            .rounded_tr(radii.top_right)
            .rounded_bl(radii.bottom_left)
            .rounded_br(radii.bottom_right)
            .bg(t.window)
            .text_color(t.ink)
            .when(framed, |root| {
                root.child(
                    drag_region(div().id("window-drag"))
                        .absolute()
                        .top_0()
                        .left_0()
                        .right_0()
                        .h(px(56.)),
                )
            })
            .child(div().relative().size_full().child(content))
            .children(self.reveal.as_ref().map(|(reveal, _)| reveal.clone()))
            .children(self.perf_hud.clone().map(deferred))
    }
}
