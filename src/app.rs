use gpui_kit::component::{ActiveTheme as _, v_flex};
use gpui_kit::*;
use tokio::task::JoinHandle;

use crate::api::{Authenticated, Session};
use crate::auth::{Sessions, Startup};
use crate::components::login::{LoginView, SignedIn};
use crate::components::main_view::MainView;
use crate::components::sign_out_button::{SignOutButton, SignOutRequested};
use crate::components::theme_toggle::ThemeToggle;
use crate::runtime::{RUNTIME, spawn_request};
use crate::settings::AppSettings;
use crate::store::Store;

pub struct Lemon {
    screen: Screen,
    sessions: Option<Sessions>,
    remembering: Option<JoinHandle<()>>,
    signing_out: Option<Task<()>>,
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
    pub(crate) fn main_view(window: &Window, cx: &App) -> Option<Entity<MainView>> {
        let root = window.root::<gpui_kit::base::Root>()??;
        let lemon = root.read(cx).view().clone().downcast::<Self>().ok()?;
        match &lemon.read(cx).screen {
            Screen::Main { view, .. } => Some(view.clone()),
            _ => None,
        }
    }

    pub fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let startup = spawn_request(
            window,
            cx,
            async {
                let store = Store::open()
                    .await
                    .inspect_err(|error| {
                        eprintln!("lemon: can't open preferences database: {error}")
                    })
                    .ok();
                let settings = AppSettings::load(store.clone()).await;
                Ok((store, settings))
            },
            |this, result, window, cx| match result {
                Ok((store, settings)) => {
                    settings.install(cx);
                    this.restore_session(Sessions::new(store), window, cx);
                }
                Err(error) => this.show_login(Some(error.to_string()), window, cx),
            },
        );
        Self {
            screen: Screen::Starting { _task: startup },
            sessions: None,
            remembering: None,
            signing_out: None,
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
                Err(error) => this.show_login(Some(error.to_string()), window, cx),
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
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let content = match &self.screen {
            Screen::Starting { .. } => v_flex()
                .size_full()
                .items_center()
                .justify_center()
                .text_color(cx.theme().muted_foreground)
                .child("Signing in…")
                .into_any_element(),
            Screen::Login { view, .. } => div()
                .size_full()
                .relative()
                .child(view.clone())
                .child(div().absolute().top_2().right_2().child(ThemeToggle))
                .into_any_element(),
            Screen::Main { view, .. } => view.clone().into_any_element(),
        };
        div()
            .size_full()
            .bg(cx.theme().background)
            .text_color(cx.theme().foreground)
            .child(content)
    }
}
