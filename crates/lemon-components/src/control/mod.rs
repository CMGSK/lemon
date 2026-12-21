use std::rc::Rc;

use gpui_kit::*;

use lemon_theme::surface::press_guard;
use lemon_theme::tokens::Tokens;

const RING: Pixels = px(2.);

pub type OnClick = Box<dyn Fn(&ClickEvent, &mut Window, &mut App)>;
pub(crate) type OnSelect<T> = Rc<dyn Fn(T, &mut Window, &mut App)>;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Tone {
    #[default]
    Accent,
    Online,
    Idle,
    Danger,
}

impl Tone {
    pub fn color(self, t: &Tokens) -> Hsla {
        match self {
            Self::Accent => t.accent_text,
            Self::Online => t.online,
            Self::Idle => t.idle,
            Self::Danger => t.danger,
        }
    }
}

pub fn focus_ring(color: Hsla) -> BoxShadow {
    BoxShadow {
        color,
        offset: point(px(0.), px(0.)),
        blur_radius: px(0.),
        spread_radius: RING,
        inset: true,
    }
}

pub fn focusable(el: Stateful<Div>, mut shadows: Vec<BoxShadow>, ring: Hsla) -> Stateful<Div> {
    shadows.push(focus_ring(ring));
    el.tab_index(0)
        .focus_visible(move |style| style.shadow(shadows).opacity(1.))
}

pub fn clickable(
    el: Stateful<Div>,
    label: impl Into<SharedString>,
    cx: &App,
    on_click: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
) -> Stateful<Div> {
    let el = el.role(Role::Button).aria_label(label).cursor_pointer();
    let el = focusable(el, Vec::new(), Tokens::get(cx).accent_text);
    pressable(el, Some(Box::new(on_click)))
}

pub fn pressable(el: Stateful<Div>, on_click: Option<OnClick>) -> Stateful<Div> {
    let el = press_guard(el);
    match on_click {
        Some(on_click) => el
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .on_click(move |event, window, cx| {
                cx.stop_propagation();
                on_click(event, window, cx);
            }),
        None => el,
    }
}
