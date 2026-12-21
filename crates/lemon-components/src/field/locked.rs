use gpui_kit::assets::IconName;
use gpui_kit::component::Icon;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use super::well;
use crate::button::DISABLED;
use lemon_theme::tokens::{ControlSize, Tokens};

#[derive(IntoElement)]
pub struct LockedField {
    text: SharedString,
    filled: bool,
    tall: bool,
}

impl LockedField {
    pub fn new(value: impl Into<SharedString>) -> Self {
        Self {
            text: value.into(),
            filled: true,
            tall: false,
        }
    }

    pub fn empty(placeholder: impl Into<SharedString>) -> Self {
        Self {
            filled: false,
            ..Self::new(placeholder)
        }
    }

    pub fn tall(mut self) -> Self {
        self.tall = true;
        self
    }
}

impl RenderOnce for LockedField {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        let t = Tokens::get(cx);
        let size = ControlSize::Medium;
        well(false, cx)
            .h(size.height())
            .when(self.tall, |field| field.h(px(76.)))
            .px(px(size.padding()))
            .py(px(7.))
            .gap(px(8.))
            .items_start()
            .opacity(DISABLED)
            .cursor_not_allowed()
            .text_size(size.text())
            .line_height(px(18.))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .text_color(if self.filled { t.ink } else { t.ink_muted })
                    .child(self.text),
            )
            .child(
                Icon::new(IconName::Lock)
                    .size(px(12.))
                    .mt(px(3.))
                    .flex_none()
                    .text_color(t.ink_muted),
            )
    }
}
