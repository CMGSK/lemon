use gpui_kit::assets::IconName;
use gpui_kit::component::{Icon, h_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use crate::button::DISABLED;
use crate::control::{OnClick, Tone, focusable, pressable};
use lemon_theme::motion::Glide;
use lemon_theme::tokens::{ControlSize, Radius, TextSize, Tokens};

#[derive(IntoElement)]
pub struct NavItem {
    id: ElementId,
    icon: IconName,
    label: SharedString,
    active: Option<Glide>,
    quiet: bool,
    tone: Option<Tone>,
    disabled: bool,
    trailing: Option<AnyElement>,
    on_click: Option<OnClick>,
}

impl NavItem {
    pub fn new(id: impl Into<ElementId>, icon: IconName, label: impl Into<SharedString>) -> Self {
        Self {
            id: id.into(),
            icon,
            label: label.into(),
            active: None,
            quiet: false,
            tone: None,
            disabled: false,
            trailing: None,
            on_click: None,
        }
    }

    pub fn active(mut self, glide: Option<Glide>) -> Self {
        self.active = glide;
        self
    }

    pub fn quiet(mut self) -> Self {
        self.quiet = true;
        self
    }

    pub fn tone(mut self, tone: Tone) -> Self {
        self.tone = Some(tone);
        self
    }

    pub fn disabled(mut self, disabled: bool) -> Self {
        self.disabled = disabled;
        self
    }

    pub fn trailing(mut self, trailing: impl IntoElement) -> Self {
        self.trailing = Some(trailing.into_any_element());
        self
    }

    pub fn on_click(
        mut self,
        on_click: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.on_click = Some(Box::new(on_click));
        self
    }
}

impl RenderOnce for NavItem {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        let t = Tokens::get(cx);
        let (hover, ink) = match self.tone.map(|tone| tone.color(t)) {
            Some(color) => (color.opacity(0.12), color),
            None => (t.hover, t.ink),
        };
        let active = self.active.is_some();
        let selector = self.id.clone();
        let item = h_flex()
            .id(self.id)
            .debug_selector(move || selector.to_string())
            .role(Role::Button)
            .aria_label(self.label.clone())
            .aria_selected(active)
            .aria_disabled(self.disabled)
            .relative()
            .w_full()
            .h(ControlSize::Medium.height())
            .px(px(10.))
            .gap(px(10.))
            .items_center()
            .rounded(t.radius(Radius::Control))
            .text_size(TextSize::Label)
            .text_color(if self.quiet { t.ink_muted } else { ink })
            .children(self.active.map(|glide| glide.mark()))
            .when(active, |item| item.font_weight(FontWeight::MEDIUM))
            .when(self.disabled, |item| {
                item.opacity(DISABLED).cursor_not_allowed()
            })
            .when(!self.disabled, |item| item.cursor_pointer())
            .when(!self.disabled && !active, |item| {
                item.hover(move |s| s.bg(hover).text_color(ink))
            })
            .child(
                Icon::new(self.icon)
                    .size(px(16.))
                    .flex_none()
                    .when(!active && !self.quiet && self.tone.is_none(), |icon| {
                        icon.text_color(t.ink_muted)
                    }),
            )
            .child(div().flex_1().min_w_0().truncate().child(self.label))
            .children(self.trailing);
        let item = match self.disabled {
            true => item,
            false => focusable(item, Vec::new(), t.accent_text),
        };
        pressable(item, self.on_click.filter(|_| !self.disabled))
    }
}
