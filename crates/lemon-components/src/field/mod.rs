use gpui_kit::assets::IconName;
use gpui_kit::component::input::{Input, InputState, Textarea, TextareaState};
use gpui_kit::component::{Icon, Sizable as _, h_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use crate::button::DISABLED;
use crate::control::focus_ring;
use lemon_theme::tokens::{ControlSize, Radius, Tokens};

mod locked;
mod select;
#[cfg(test)]
mod tests;

pub use locked::LockedField;
pub use select::Select;

pub(crate) const PAD: f32 = 3.;

pub(crate) fn well(focused: bool, cx: &App) -> Div {
    let t = Tokens::get(cx);
    h_flex()
        .w_full()
        .rounded(t.radius(Radius::Control))
        .bg(t.well)
        .shadow(vec![match focused {
            true => focus_ring(t.accent_text.opacity(0.6)),
            false => t.edge(),
        }])
}

#[derive(IntoElement)]
pub struct TextField {
    state: Entity<InputState>,
    icon: Option<IconName>,
    label: Option<SharedString>,
    disabled: bool,
}

impl TextField {
    pub fn new(state: &Entity<InputState>) -> Self {
        Self {
            state: state.clone(),
            icon: None,
            label: None,
            disabled: false,
        }
    }

    pub fn search(state: &Entity<InputState>) -> Self {
        Self::new(state).icon(IconName::Search)
    }

    pub fn icon(mut self, icon: IconName) -> Self {
        self.icon = Some(icon);
        self
    }

    pub fn label(mut self, label: impl Into<SharedString>) -> Self {
        self.label = Some(label.into());
        self
    }

    pub fn disabled(mut self, disabled: bool) -> Self {
        self.disabled = disabled;
        self
    }
}

impl RenderOnce for TextField {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let size = ControlSize::Medium;
        let focused = self.state.read(cx).focus_handle(cx).is_focused(window);
        let t = Tokens::get(cx);
        let icon = self.icon.map(|icon| {
            Icon::new(icon)
                .size(size.icon())
                .flex_none()
                .text_color(if focused { t.ink_muted } else { t.ink_faint })
        });
        let state = self.state.clone();
        well(focused, cx)
            .h(size.height())
            .pl(px(if icon.is_some() { 10. } else { 4. }))
            .pr(px(4.))
            .items_center()
            .map(|field| match self.disabled {
                true => field.opacity(DISABLED),
                false => {
                    field
                        .cursor_text()
                        .on_mouse_down(MouseButton::Left, move |_, window, cx| {
                            state.update(cx, |state, cx| state.focus(window, cx));
                            window.prevent_default();
                        })
                }
            })
            .children(icon)
            .child(
                div().flex_1().min_w_0().child(
                    Input::new(&self.state)
                        .appearance(false)
                        .small()
                        .text_size(size.text())
                        .disabled(self.disabled)
                        .when_some(self.label, |input, label| input.aria_label(label)),
                ),
            )
    }
}

#[derive(IntoElement)]
pub struct TextArea {
    state: Entity<TextareaState>,
    label: SharedString,
    height: Pixels,
}

impl TextArea {
    pub fn new(
        state: &Entity<TextareaState>,
        label: impl Into<SharedString>,
        height: Pixels,
    ) -> Self {
        Self {
            state: state.clone(),
            label: label.into(),
            height,
        }
    }
}

impl RenderOnce for TextArea {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let focused = self.state.read(cx).focus_handle(cx).is_focused(window);
        well(focused, cx)
            .h(self.height)
            .p(px(4.))
            .items_start()
            .overflow_hidden()
            .child(
                Textarea::new(&self.state)
                    .appearance(false)
                    .aria_label(self.label)
                    .text_size(ControlSize::Medium.text())
                    .h_full(),
            )
    }
}
