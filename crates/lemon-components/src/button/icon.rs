use gpui_kit::accesskit::Toggled;
use gpui_kit::assets::IconName;
use gpui_kit::component::{Icon, Selectable};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use super::{DISABLED, PRESSED, flat};
use crate::control::{OnClick, Tone, focusable, pressable};
use crate::glyph::IconSwap;
use lemon_theme::motion;
use lemon_theme::surface::Tip as _;
use lemon_theme::tokens::{ControlSize, Radius, Tokens, over};

#[derive(Clone, Copy, Default, PartialEq, Eq)]
enum Look {
    #[default]
    Plain,
    Tile,
    Floating,
    Solid,
}

#[derive(Clone, Copy, Default, PartialEq, Eq)]
enum Width {
    #[default]
    Square,
    Narrow,
    Fill,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Side {
    Left,
    Right,
}

#[derive(IntoElement)]
pub struct IconButton {
    id: ElementId,
    icon: IconName,
    icon_on: Option<IconName>,
    label: SharedString,
    look: Look,
    size: ControlSize,
    width: Width,
    joined: Option<Side>,
    tone: Option<Tone>,
    toggled: Option<bool>,
    active: bool,
    open: bool,
    disabled: bool,
    reveal: Option<SharedString>,
    on_click: Option<OnClick>,
}

impl IconButton {
    pub fn new(id: impl Into<ElementId>, icon: IconName, label: impl Into<SharedString>) -> Self {
        Self {
            id: id.into(),
            icon,
            icon_on: None,
            label: label.into(),
            look: Look::default(),
            size: ControlSize::default(),
            width: Width::default(),
            joined: None,
            tone: None,
            toggled: None,
            active: false,
            open: false,
            disabled: false,
            reveal: None,
            on_click: None,
        }
    }

    pub fn tile(mut self) -> Self {
        self.look = Look::Tile;
        self
    }

    pub fn floating(mut self) -> Self {
        self.look = Look::Floating;
        self
    }

    pub fn solid(mut self) -> Self {
        self.look = Look::Solid;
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

    pub fn narrow(mut self) -> Self {
        self.width = Width::Narrow;
        self
    }

    pub fn fill(mut self) -> Self {
        self.width = Width::Fill;
        self
    }

    pub fn joined(mut self, side: Side) -> Self {
        self.joined = Some(side);
        self
    }

    pub fn tone(mut self, tone: Tone) -> Self {
        self.tone = Some(tone);
        self
    }

    pub fn toggled(mut self, on: bool) -> Self {
        self.toggled = Some(on);
        self
    }

    pub fn toggled_icon(mut self, icon: IconName) -> Self {
        self.icon_on = Some(icon);
        self
    }

    pub fn active(mut self, active: bool) -> Self {
        self.active = active;
        self
    }

    pub fn disabled(mut self, disabled: bool) -> Self {
        self.disabled = disabled;
        self
    }

    pub fn reveal_with(mut self, group: impl Into<SharedString>) -> Self {
        self.reveal = Some(group.into());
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

impl Selectable for IconButton {
    fn selected(mut self, selected: bool) -> Self {
        self.open = selected;
        self
    }

    fn is_selected(&self) -> bool {
        self.open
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
    fn of(look: Look, tone: Option<Tone>, t: &Tokens) -> Self {
        let color = tone.unwrap_or_default().color(t);
        let plain = Self {
            fill: transparent_black(),
            hover: t.hover,
            text: t.ink_muted,
            hover_text: tone.map_or(t.ink, |tone| tone.color(t)),
            shadows: Vec::new(),
            ring: t.accent_text,
        };
        match look {
            Look::Plain => plain,
            Look::Tile => Self {
                fill: t.capsule,
                hover: over(t.capsule, t.hover),
                shadows: t.capsule_shadow(),
                ..plain
            },
            Look::Floating => Self {
                fill: t.raised,
                hover: over(t.raised, t.hover),
                text: t.ink,
                shadows: t.floating_control_shadow(),
                ..plain
            },
            Look::Solid => Self {
                fill: color,
                hover: color.opacity(0.88),
                text: white(),
                hover_text: white(),
                shadows: Vec::new(),
                ring: white(),
            },
        }
    }

    fn lit(self, color: Hsla, by: f32, t: &Tokens) -> Self {
        let deep = Hsla {
            l: color.l * 0.82,
            ..color
        };
        Self {
            fill: motion::mix(self.fill, over(self.fill, color.opacity(0.16)), by),
            hover: motion::mix(self.hover, over(self.fill, color.opacity(0.26)), by),
            text: motion::mix(self.text, color, by),
            hover_text: motion::mix(t.ink, deep, by),
            ..self
        }
    }
}

impl RenderOnce for IconButton {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let lit = self
            .toggled
            .map(|on| motion::fade(self.id.clone(), on, motion::STANDARD, window, cx));
        let t = Tokens::get(cx);
        let mut paint = Paint::of(self.look, self.tone, t);
        if let Some(by) = lit {
            paint = paint.lit(self.tone.unwrap_or_default().color(t), by, t);
        }
        if self.disabled {
            paint.shadows = flat(paint.shadows, t);
        }
        if self.open || self.active {
            (paint.fill, paint.text) = (paint.hover, paint.hover_text);
        }
        let (hover, hover_text) = (paint.hover, paint.hover_text);
        let (height, live) = (self.size.height(), !self.disabled);
        let radius = match self.look {
            Look::Floating => t.pill(height),
            _ => t.radius(Radius::Control),
        };
        let icon = match self.width {
            Width::Narrow => ControlSize::Small.icon(),
            _ => self.size.lone_icon(),
        };
        let selector = self.id.clone();
        let button = div()
            .id(self.id)
            .debug_selector(move || selector.to_string())
            .role(Role::Button)
            .aria_label(self.label.clone())
            .aria_disabled(!live)
            .flex()
            .items_center()
            .justify_center()
            .h(height)
            .map(|button| match (self.width, self.look) {
                (Width::Fill, _) => button.flex_1().min_w_0(),
                (Width::Narrow, _) => button.flex_none().w(px(24.)),
                (Width::Square, Look::Solid) => button.flex_none().w(height + px(12.)),
                (Width::Square, _) => button.flex_none().w(height),
            })
            .map(|button| match self.joined {
                Some(Side::Left) => button.rounded_l(radius),
                Some(Side::Right) => button.rounded_r(radius),
                None => button.rounded(radius),
            })
            .bg(paint.fill)
            .shadow(paint.shadows.clone())
            .text_color(paint.text)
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
            .when(!self.open, |button| button.tip(self.label))
            .when(self.active, |button| button.aria_expanded(true))
            .child(match (self.icon_on, lit) {
                (Some(on), Some(by)) => IconSwap::new(self.icon, on, by, icon).into_any_element(),
                _ => Icon::new(self.icon)
                    .size(icon)
                    .flex_none()
                    .into_any_element(),
            });
        let button = match live {
            true => focusable(button, paint.shadows, paint.ring),
            false => button,
        };
        let button = match self.reveal {
            Some(group) => button.opacity(0.).group_hover(group, |s| s.opacity(1.)),
            None => button,
        };
        pressable(button, self.on_click.filter(|_| live))
    }
}
