use std::rc::Rc;

use gpui_kit::accesskit::Toggled;
use gpui_kit::component::{h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use crate::badge::Badge;
use crate::button::DISABLED;
use crate::control::{OnSelect, focusable, pressable};
use lemon_theme::surface::Tip as _;
use lemon_theme::tokens::{ControlSize, Radius, Tokens};

pub struct Blocked {
    pub tag: &'static str,
    pub reason: &'static str,
}

#[derive(IntoElement)]
pub struct RadioGroup<T: Copy + PartialEq + 'static> {
    id: ElementId,
    options: Vec<(T, SharedString)>,
    selected: T,
    blocked: Option<Box<dyn Fn(T) -> Option<Blocked>>>,
    on_select: Option<OnSelect<T>>,
}

impl<T: Copy + PartialEq + 'static> RadioGroup<T> {
    pub fn new<L: Into<SharedString>>(
        id: impl Into<ElementId>,
        options: impl IntoIterator<Item = (T, L)>,
        selected: T,
    ) -> Self {
        Self {
            id: id.into(),
            options: options.into_iter().map(|(v, l)| (v, l.into())).collect(),
            selected,
            blocked: None,
            on_select: None,
        }
    }

    pub fn blocked(mut self, blocked: impl Fn(T) -> Option<Blocked> + 'static) -> Self {
        self.blocked = Some(Box::new(blocked));
        self
    }

    pub fn on_select(mut self, on_select: impl Fn(T, &mut Window, &mut App) + 'static) -> Self {
        self.on_select = Some(Rc::new(on_select));
        self
    }
}

impl<T: Copy + PartialEq + 'static> RenderOnce for RadioGroup<T> {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        let t = Tokens::get(cx);
        let (hover, ink) = (t.hover, t.ink);
        let size = ControlSize::Medium;
        let rows = self
            .options
            .into_iter()
            .enumerate()
            .map(|(index, (value, label))| {
                let selected = value == self.selected;
                let blocked = self.blocked.as_deref().and_then(|blocked| blocked(value));
                let dot = div()
                    .flex()
                    .flex_none()
                    .items_center()
                    .justify_center()
                    .size(px(14.))
                    .rounded_full()
                    .border_1()
                    .border_color(if selected { t.accent } else { t.ink_faint })
                    .when(selected, |dot| {
                        dot.child(div().size(px(6.)).rounded_full().bg(t.accent))
                    });
                let selector = format!("{}-{index}", self.id);
                let row = h_flex()
                    .id((self.id.clone(), SharedString::from(index.to_string())))
                    .debug_selector(move || selector)
                    .role(Role::RadioButton)
                    .aria_label(label.clone())
                    .aria_toggled(if selected {
                        Toggled::True
                    } else {
                        Toggled::False
                    })
                    .aria_disabled(blocked.is_some())
                    .items_center()
                    .gap(px(8.))
                    .h(size.height())
                    .px(px(8.))
                    .rounded(t.radius(Radius::Control))
                    .text_size(size.text())
                    .text_color(if selected { t.ink } else { t.ink_muted })
                    .child(dot)
                    .child(div().flex_1().min_w_0().truncate().child(label));
                if let Some(Blocked { tag, reason }) = blocked {
                    return row
                        .opacity(DISABLED)
                        .cursor_not_allowed()
                        .tip(reason)
                        .child(Badge::new(tag))
                        .into_any_element();
                }
                let on_click = self.on_select.clone().map(|on_select| {
                    Box::new(move |_: &ClickEvent, window: &mut Window, cx: &mut App| {
                        on_select(value, window, cx);
                    }) as _
                });
                let row = row
                    .cursor_pointer()
                    .hover(move |s| s.bg(hover).text_color(ink));
                pressable(focusable(row, Vec::new(), t.accent_text), on_click).into_any_element()
            });
        v_flex().children(rows)
    }
}
