//! How lemon's context menus look: a wide card of roomy rows, each a
//! sentence-case label with its icon at the far end.

use gpui_kit::assets::IconName;
use gpui_kit::component::Icon;
use gpui_kit::component::menu::{PopupMenu, PopupMenuItem};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use crate::design::tokens::Tokens;

const MIN_WIDTH: f32 = 220.;
const ROW_PADDING_Y: f32 = 7.;
const ICON_SIZE: f32 = 16.;

/// Sizes a menu so its rows don't crowd their icons.
pub(in crate::components) fn card(menu: PopupMenu) -> PopupMenu {
    menu.min_w(px(MIN_WIDTH))
}

/// One action in a context menu, finished by `on_click` or `disabled`.
pub(in crate::components) struct Row {
    label: SharedString,
    icon: IconName,
    danger: bool,
}

pub(in crate::components) fn row(label: impl Into<SharedString>, icon: IconName) -> Row {
    Row {
        label: label.into(),
        icon,
        danger: false,
    }
}

impl Row {
    /// Marks an action that destroys something, drawn in the danger color.
    pub fn danger(mut self) -> Self {
        self.danger = true;
        self
    }

    pub fn on_click(
        self,
        handler: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
    ) -> PopupMenuItem {
        self.item(true).on_click(handler)
    }

    /// An action that doesn't work yet.
    pub fn disabled(self) -> PopupMenuItem {
        self.item(false).disabled(true)
    }

    fn item(self, enabled: bool) -> PopupMenuItem {
        let Row {
            label,
            icon,
            danger,
        } = self;
        // A disabled row takes the menu's muted ink, danger or not.
        let red = danger && enabled;
        PopupMenuItem::element({
            let label = label.clone();
            move |_, cx| {
                let t = Tokens::get(cx);
                div()
                    .flex()
                    .items_center()
                    .flex_1()
                    .min_w_0()
                    .py(px(ROW_PADDING_Y))
                    .gap_3()
                    .justify_between()
                    .when(red, |row| row.text_color(t.danger))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .overflow_hidden()
                            .whitespace_nowrap()
                            .text_ellipsis()
                            .child(label.clone()),
                    )
                    .child(Icon::new(icon).size(px(ICON_SIZE)).flex_none())
            }
        })
        .accessibility_label(label)
    }
}
