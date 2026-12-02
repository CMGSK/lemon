use gpui_kit::component::{ActiveTheme as _, v_flex};
use gpui_kit::*;

use crate::api::{self, Authenticated};
use crate::auth::{Sessions, Startup};
use crate::components::login::LoginView;
use crate::components::main_view::MainView;
use crate::components::theme_toggle::ThemeToggle;
use crate::runtime::{RUNTIME, spawn_request};

pub struct Lemon {
    screen: Screen,
    sessions: Option<Sessions>,
}

enum Screen {
    Starting {
        _task: Task<()>,
    },
    Login {
        view: Entity<LoginView>,
        _signed_in: Subscription,
    },
    Main(Entity<MainView>),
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
        self.screen = Screen::Main(cx.new(|cx| MainView::new(auth, window, cx)));
        cx.notify();
    }

    fn signed_in(
        &mut self,
        _: &Entity<LoginView>,
        auth: &Authenticated,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some(sessions) = self.sessions.clone() {
            let session = auth.session.clone();
            RUNTIME.spawn(async move { sessions.remember(&session).await });
        }
        self.show_main(auth, window, cx);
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
            Screen::Main(view) => view.clone().into_any_element(),
        };
        div()
            .size_full()
            .bg(cx.theme().background)
            .text_color(cx.theme().foreground)
            .child(content)
    }
}
