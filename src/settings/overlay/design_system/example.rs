use gpui_kit::component::{WindowExt as _, h_flex, notification::Notification, v_flex};
use gpui_kit::*;

use lemon_theme::tokens::{TextSize, Tokens};

#[derive(IntoElement)]
pub(super) struct Example {
    label: &'static str,
    note: Option<&'static str>,
    stacked: bool,
    children: Vec<AnyElement>,
}

impl Example {
    pub(super) fn new(label: &'static str) -> Self {
        Self {
            label,
            note: None,
            stacked: false,
            children: Vec::new(),
        }
    }

    pub(super) fn note(mut self, note: &'static str) -> Self {
        self.note = Some(note);
        self
    }

    pub(super) fn stacked(mut self) -> Self {
        self.stacked = true;
        self
    }
}

impl ParentElement for Example {
    fn extend(&mut self, elements: impl IntoIterator<Item = AnyElement>) {
        self.children.extend(elements);
    }
}

impl RenderOnce for Example {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        let t = Tokens::get(cx);
        let samples = match self.stacked {
            true => v_flex().w_full().gap(px(10.)),
            false => h_flex().w_full().flex_wrap().items_center().gap(px(10.)),
        };
        v_flex()
            .w_full()
            .gap(px(10.))
            .child(
                v_flex()
                    .gap(px(2.))
                    .child(
                        div()
                            .text_size(TextSize::Label)
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(t.ink)
                            .child(self.label),
                    )
                    .children(self.note.map(|note| {
                        div()
                            .text_size(TextSize::Body)
                            .text_color(t.ink_muted)
                            .child(note)
                    })),
            )
            .child(samples.children(self.children))
    }
}

pub(super) fn says(message: &'static str) -> impl Fn(&ClickEvent, &mut Window, &mut App) + 'static {
    move |_, window, cx| window.push_notification(Notification::success(message), cx)
}

pub(super) fn held<T: Clone + 'static>(
    key: impl Into<ElementId>,
    initial: T,
    window: &mut Window,
    cx: &mut App,
) -> (T, impl Fn(T, &mut App) + Clone + 'static) {
    let state = window.use_keyed_state(key, cx, |_, _| initial);
    let value = state.read(cx).clone();
    let set = move |value, cx: &mut App| {
        state.update(cx, |state, cx| {
            *state = value;
            cx.notify();
        });
    };
    (value, set)
}
