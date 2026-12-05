use gpui_kit::component::{ActiveTheme as _, v_flex};
use gpui_kit::*;
use tokio::task::JoinHandle;

use crate::api::{self, Authenticated, Session};
use crate::auth::{Sessions, Startup};
use crate::components::login::{LoginView, SignedIn};
use crate::components::main_view::MainView;
use crate::components::sign_out_button::{SignOutButton, SignOutRequested};
use crate::components::theme_toggle::ThemeToggle;
use crate::runtime::{RUNTIME, spawn_request};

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
    pub fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let startup = spawn_request(
            window,
            cx,
            async {
                let sessions = Sessions::open().await;
                let startup = sessions.restore().await;
                Ok::<_, api::Error>((sessions, startup))
            },
            |this, result, window, cx| {
                let startup = match result {
                    Ok((sessions, startup)) => {
                        this.sessions = Some(sessions);
                        startup
                    }
                    Err(error) => Startup::SignIn {
                        notice: Some(error.to_string()),
                    },
                };
                match startup {
                    Startup::SignedIn(auth) => this.show_main(&auth, window, cx),
                    Startup::SignIn { notice } => this.show_login(notice, window, cx),
                }
            },
        );
        Self {
            screen: Screen::Starting { _task: startup },
            sessions: None,
            remembering: None,
            signing_out: None,
        }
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
                    .forget()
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
