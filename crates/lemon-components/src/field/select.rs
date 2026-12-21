use std::rc::Rc;

use gpui_kit::component::{
    Sizable as _,
    button::{Button as KitButton, ButtonVariants as _},
    menu::{DropdownMenu as _, PopupMenuItem},
};
use gpui_kit::*;

use super::{PAD, well};
use crate::button::IconButton;
use crate::control::OnSelect;
use lemon_theme::tokens::{ControlSize, Radius, Tokens};

#[derive(IntoElement)]
pub struct Select<T: Clone + PartialEq + 'static> {
    id: ElementId,
    label: SharedString,
    options: Vec<(T, SharedString)>,
    selected: T,
    trailing: Option<IconButton>,
    on_select: Option<OnSelect<T>>,
}

impl<T: Clone + PartialEq + 'static> Select<T> {
    pub fn new<L: Into<SharedString>>(
        id: impl Into<ElementId>,
        label: impl Into<SharedString>,
        options: impl IntoIterator<Item = (T, L)>,
        selected: T,
    ) -> Self {
        Self {
            id: id.into(),
            label: label.into(),
            options: options.into_iter().map(|(v, l)| (v, l.into())).collect(),
            selected,
            trailing: None,
            on_select: None,
        }
    }

    pub fn trailing(mut self, button: IconButton) -> Self {
        self.trailing = Some(button.small());
        self
    }

    pub fn on_select(mut self, on_select: impl Fn(T, &mut Window, &mut App) + 'static) -> Self {
        self.on_select = Some(Rc::new(on_select));
        self
    }
}

impl<T: Clone + PartialEq + 'static> RenderOnce for Select<T> {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        let size = ControlSize::Medium;
        let current = self
            .options
            .iter()
            .find(|(value, _)| *value == self.selected)
            .map(|(_, label)| label.clone())
            .unwrap_or_default();
        let (options, selected, on_select) = (self.options, self.selected, self.on_select);
        let trigger = KitButton::new(self.id)
            .w_full()
            .h(size.height() - px(2. * PAD))
            .px(px(size.padding() - PAD))
            .rounded(Tokens::get(cx).radius_within(Radius::Control, PAD))
            .text_size(size.text())
            .ghost()
            .small()
            .accessibility_label(format!("{}: {current}", self.label))
            .label(current)
            .dropdown_caret(true)
            .dropdown_menu_with_anchor(Anchor::TopRight, move |menu, _, _| {
                let menu = options.iter().fold(menu, |menu, (value, label)| {
                    let item = PopupMenuItem::new(label.clone()).checked(*value == selected);
                    let (value, on_select) = (value.clone(), on_select.clone());
                    menu.item(item.on_click(move |_, window, cx| {
                        if let Some(on_select) = &on_select {
                            on_select(value.clone(), window, cx);
                        }
                    }))
                });
                menu.scrollable(true)
            });
        well(false, cx)
            .h(size.height())
            .p(px(PAD))
            .gap(px(2.))
            .items_center()
            .child(div().flex_1().min_w_0().child(trigger))
            .children(self.trailing)
    }
}
