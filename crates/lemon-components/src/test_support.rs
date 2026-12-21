use std::cell::{Cell, RefCell};
use std::rc::Rc;

use gpui_kit::base::Root;
use gpui_kit::component::input::{Input, InputState};
use gpui_kit::{
    AnyElement, App, AppContext as _, Context, Entity, Focusable as _, InteractiveElement as _,
    IntoElement, KeyUpEvent, Keystroke, Modifiers, ParentElement as _, Render,
    StatefulInteractiveElement as _, Styled as _, TestAppContext, VisualTestContext, Window, div,
    px,
};

use lemon_theme::tokens::{AvatarShape, DarkTheme, Look, Palette, Radius};

type Build = Box<dyn Fn(&mut Window, &mut App) -> AnyElement>;

struct Host {
    input: Entity<InputState>,
    build: Build,
    row_clicks: Rc<Cell<usize>>,
}

impl Render for Host {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let row_clicks = self.row_clicks.clone();
        div()
            .id("row")
            .size_full()
            .flex()
            .items_start()
            .on_click(move |_, _, _| row_clicks.set(row_clicks.get() + 1))
            .child(div().w(px(200.)).child(Input::new(&self.input)))
            .child((self.build)(window, cx))
    }
}

pub(crate) struct Shown {
    pub(crate) input: Entity<InputState>,
    pub(crate) row_clicks: Rc<Cell<usize>>,
}

impl Shown {
    pub(crate) fn input_focused(&self, cx: &mut VisualTestContext) -> bool {
        cx.update(|window, cx| self.input.read(cx).focus_handle(cx).is_focused(window))
    }
}

pub(crate) fn show<E: IntoElement>(
    build: impl Fn(&mut Window, &mut App) -> E + 'static,
    cx: &mut TestAppContext,
) -> (Shown, &mut VisualTestContext) {
    cx.update(|cx| {
        gpui_kit::init(cx);
        lemon_theme::install(
            Look {
                palette: Palette::Dark(DarkTheme::default()),
                glass: false,
                corner_radius: Radius::DEFAULT_SCALE,
                avatar_shape: AvatarShape::default(),
            },
            cx,
        );
    });
    let row_clicks = Rc::new(Cell::new(0));
    let mut input = None;
    let (_, cx) = cx.add_window_view(|window, cx| {
        let host = cx.new(|cx| Host {
            input: input
                .insert(cx.new(|cx| InputState::new(window, cx)))
                .clone(),
            build: Box::new(move |window, cx| build(window, cx).into_any_element()),
            row_clicks: row_clicks.clone(),
        });
        Root::new(host, window, cx)
    });
    let input = input.unwrap();
    cx.update(|window, cx| {
        input.update(cx, |input, cx| input.focus(window, cx));
        window.draw(cx).clear(cx);
    });
    (Shown { input, row_clicks }, cx)
}

pub(crate) fn click(selector: &'static str, cx: &mut VisualTestContext) {
    let bounds = cx.debug_bounds(selector).expect(selector);
    cx.simulate_click(bounds.center(), Modifiers::default());
}

pub(crate) fn press(key: &'static str, cx: &mut VisualTestContext) {
    cx.simulate_keystrokes(key);
    cx.simulate_event(KeyUpEvent {
        keystroke: Keystroke::parse(key).unwrap(),
    });
}

pub(crate) struct Heard<T>(Rc<RefCell<Vec<T>>>);

impl<T> Clone for Heard<T> {
    fn clone(&self) -> Self {
        Self(self.0.clone())
    }
}

impl<T> Heard<T> {
    pub(crate) fn new() -> Self {
        Self(Rc::default())
    }

    pub(crate) fn hear(&self, value: T) {
        self.0.borrow_mut().push(value);
    }

    pub(crate) fn take(&self) -> Vec<T> {
        self.0.take()
    }
}
