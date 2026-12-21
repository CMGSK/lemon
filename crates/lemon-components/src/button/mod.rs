use gpui_kit::accesskit::Toggled;
use gpui_kit::assets::IconName;
use gpui_kit::component::{Icon, Sizable as _, h_flex, spinner::Spinner};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use crate::control::{OnClick, focusable, pressable};
use lemon_theme::motion;
use lemon_theme::surface::Tip as _;
use lemon_theme::tokens::{ControlSize, Palette, Radius, Tokens, over};

mod icon;
#[cfg(test)]
mod tests;

pub use icon::{IconButton, Side};

pub(crate) const DISABLED: f32 = 0.5;
pub(crate) const PRESSED: f32 = 0.8;

#[derive(Clone, Copy, Default, PartialEq, Eq)]
enum Look {
    #[default]
    Secondary,
    Primary,
    Danger,
    Ghost,
}

#[derive(IntoElement)]
pub struct Button {
    id: ElementId,
    label: SharedString,
    icon: Option<IconName>,
    look: Look,
    size: ControlSize,
    toggled: Option<bool>,
    busy: bool,
    disabled: bool,
    full_width: bool,
    tip: Option<SharedString>,
    on_click: Option<OnClick>,
}

impl Button {
    pub fn new(id: impl Into<ElementId>, label: impl Into<SharedString>) -> Self {
        Self {
            id: id.into(),
            label: label.into(),
            icon: None,
            look: Look::default(),
            size: ControlSize::default(),
            toggled: None,
            busy: false,
            disabled: false,
            full_width: false,
            tip: None,
            on_click: None,
        }
    }

    pub fn primary(mut self) -> Self {
        self.look = Look::Primary;
        self
    }

    pub fn danger(mut self) -> Self {
        self.look = Look::Danger;
        self
    }

    pub fn ghost(mut self) -> Self {
        self.look = Look::Ghost;
        self
    }

    pub fn small(mut self) -> Self {
        self.size = ControlSize::Small;
        self
    }

    pub fn large(mut self) -> Self {
        self.size = ControlSize::Large;
        self
    }

    pub fn icon(mut self, icon: IconName) -> Self {
        self.icon = Some(icon);
        self
    }

    pub fn toggled(mut self, on: bool) -> Self {
        self.toggled = Some(on);
        self
    }

    pub fn busy(mut self, busy: bool) -> Self {
        self.busy = busy;
        self
    }

    pub fn disabled(mut self, disabled: bool) -> Self {
        self.disabled = disabled;
        self
    }

    pub fn full_width(mut self) -> Self {
        self.full_width = true;
        self
    }

    pub fn tip(mut self, tip: impl Into<SharedString>) -> Self {
        self.tip = Some(tip.into());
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

struct Paint {
    fill: Hsla,
    hover: Hsla,
    text: Hsla,
    hover_text: Hsla,
    shadows: Vec<BoxShadow>,
    ring: Hsla,
}

impl Paint {
    fn of(look: Look, t: &Tokens) -> Self {
        match look {
            Look::Secondary => Self {
                fill: t.capsule,
                hover: over(t.capsule, t.hover),
                text: t.ink,
                hover_text: t.ink,
                shadows: t.capsule_shadow(),
                ring: t.accent_text,
            },
            Look::Primary => Self {
                fill: t.accent,
                hover: over(t.accent, t.accent_ink.opacity(0.08)),
                text: t.accent_ink,
                hover_text: t.accent_ink,
                shadows: primary_shadow(t),
                ring: t.accent_ink,
            },
            Look::Danger => Self {
                fill: over(t.capsule, t.danger.opacity(0.14)),
                hover: over(t.capsule, t.danger.opacity(0.22)),
                text: t.danger,
                hover_text: t.danger,
                shadows: t.capsule_shadow(),
                ring: t.danger,
            },
            Look::Ghost => Self {
                fill: transparent_black(),
                hover: t.hover,
                text: t.ink_muted,
                hover_text: t.ink,
                shadows: Vec::new(),
                ring: t.accent_text,
            },
        }
    }

    fn lit(mut self, by: f32, t: &Tokens) -> Self {
        self.hover = motion::mix(self.hover, over(self.fill, t.accent.opacity(0.26)), by);
        self.fill = motion::mix(self.fill, over(self.fill, t.accent_wash), by);
        self.text = motion::mix(self.text, t.accent_text, by);
        self.hover_text = motion::mix(self.hover_text, t.accent_text, by);
        self
    }
}

impl RenderOnce for Button {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let lit = self
            .toggled
            .map(|on| motion::fade(self.id.clone(), on, motion::QUICK, window, cx));
        let t = Tokens::get(cx);
        let paint = Paint::of(self.look, t);
        let mut paint = match lit {
            Some(by) => paint.lit(by, t),
            None => paint,
        };
        if self.disabled {
            paint.shadows = flat(paint.shadows, t);
        }
        let (size, live) = (self.size, !self.disabled && !self.busy);
        let (hover, hover_text) = (paint.hover, paint.hover_text);
        let selector = self.id.clone();
        let icon_ink = match self.look {
            Look::Secondary if self.toggled.is_none() => t.ink_muted,
            _ => paint.text,
        };
        let pad = size.padding();
        let content = h_flex()
            .min_w_0()
            .gap(size.gap())
            .items_center()
            .when(self.busy, |content| content.opacity(0.))
            .children(self.icon.map(|icon| {
                Icon::new(icon)
                    .size(size.icon())
                    .flex_none()
                    .text_color(icon_ink)
            }))
            .child(div().min_w_0().truncate().child(self.label.clone()));
        let button = h_flex()
            .id(self.id)
            .debug_selector(move || selector.to_string())
            .role(Role::Button)
            .aria_label(self.label)
            .aria_disabled(!live)
            .relative()
            .flex_none()
            .h(size.height())
            .pl(px(if self.icon.is_some() { pad - 2. } else { pad }))
            .pr(px(pad))
            .items_center()
            .justify_center()
            .rounded(t.radius(Radius::Control))
            .bg(paint.fill)
            .shadow(paint.shadows.clone())
            .text_size(size.text())
            .font_weight(match self.look {
                Look::Primary => FontWeight::SEMIBOLD,
                _ => FontWeight::MEDIUM,
            })
            .text_color(paint.text)
            .whitespace_nowrap()
            .when(self.full_width, |button| button.w_full())
            .when(self.disabled, |button| {
                button.opacity(DISABLED).cursor_not_allowed()
            })
            .when(live, |button| {
                button
                    .cursor_pointer()
                    .hover(move |s| s.bg(hover).text_color(hover_text))
                    .active(|s| s.opacity(PRESSED))
            })
            .when_some(self.toggled, |button, on| {
                button.aria_toggled(if on { Toggled::True } else { Toggled::False })
            })
            .child(content)
            .when(self.busy, |button| {
                button.child(
                    h_flex()
                        .absolute()
                        .inset_0()
                        .items_center()
                        .justify_center()
                        .child(Spinner::new().with_size(size.icon()).color(paint.text)),
                )
            })
            .when_some(self.tip, |button, tip| button.tip(tip));
        let button = match self.disabled {
            true => button,
            false => focusable(button, paint.shadows, paint.ring),
        };
        pressable(button, self.on_click.filter(|_| live))
    }
}

fn flat(shadows: Vec<BoxShadow>, t: &Tokens) -> Vec<BoxShadow> {
    match shadows.is_empty() {
        true => shadows,
        false => vec![t.edge()],
    }
}

fn primary_shadow(t: &Tokens) -> Vec<BoxShadow> {
    if t.look.palette == Palette::Lemon {
        return t.capsule_shadow();
    }
    let layer = |color: Hsla, y: f32, blur: f32, inset: bool| BoxShadow {
        color,
        offset: point(px(0.), px(y)),
        blur_radius: px(blur),
        spread_radius: px(0.),
        inset,
    };
    vec![
        layer(white().opacity(0.36), 1., 0., true),
        layer(black().opacity(0.18), -1., 0., true),
        layer(
            black().opacity(if t.is_dark() { 0.28 } else { 0.14 }),
            2.,
            6.,
            false,
        ),
    ]
}
