use gpui_kit::component::ActiveTheme as _;
use gpui_kit::*;

use crate::api::Authenticated;
use crate::components::login::LoginView;
use crate::components::main_view::MainView;
use crate::components::theme_toggle::ThemeToggle;

pub struct Lemon {
    screen: Screen,
}

enum Screen {
    Login {
        view: Entity<LoginView>,
        _signed_in: Subscription,
    },
    Main(Entity<MainView>),
}

impl Lemon {
    pub fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let view = cx.new(|cx| LoginView::new(window, cx));
        let signed_in = cx.subscribe_in(&view, window, Self::signed_in);
        Self {
            screen: Screen::Login {
                view,
                _signed_in: signed_in,
            },
        }
    }

    fn signed_in(
        &mut self,
        _: &Entity<LoginView>,
        auth: &Authenticated,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.screen = Screen::Main(cx.new(|cx| MainView::new(auth, window, cx)));
        cx.notify();
    }
}

impl Render for Lemon {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let content = match &self.screen {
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
