use gpui_kit::accesskit::Toggled;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use crate::button::DISABLED;
use crate::control::{focusable, pressable};
use lemon_theme::tokens::Tokens;

const WIDTH: f32 = 42.;
const HEIGHT: f32 = 24.;
const PAD: f32 = 2.;
const THUMB: f32 = HEIGHT - 2. * PAD;
const TRAVEL: f32 = WIDTH - 2. * PAD - THUMB;

type OnToggle = Box<dyn Fn(bool, &mut Window, &mut App)>;

#[derive(IntoElement)]
pub struct Switch {
    id: ElementId,
    label: SharedString,
    checked: bool,
    disabled: bool,
    on_toggle: Option<OnToggle>,
}

impl Switch {
    pub fn new(id: impl Into<ElementId>, label: impl Into<SharedString>, checked: bool) -> Self {
        Self {
            id: id.into(),
            label: label.into(),
            checked,
            disabled: false,
            on_toggle: None,
        }
    }

    pub fn disabled(mut self, disabled: bool) -> Self {
        self.disabled = disabled;
        self
    }

    pub fn on_toggle(mut self, on_toggle: impl Fn(bool, &mut Window, &mut App) + 'static) -> Self {
        self.on_toggle = Some(Box::new(on_toggle));
        self
    }
}

impl RenderOnce for Switch {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        let t = Tokens::get(cx);
        let checked = self.checked;
        let (track, ring) = match checked {
            true => (t.accent, t.accent_ink),
            false => (t.ink.opacity(0.18), t.accent_text),
        };
        let selector = self.id.clone();
        let thumb = div()
            .size(px(THUMB))
            .rounded_full()
            .bg(white())
            .shadow(vec![BoxShadow {
                color: black().opacity(0.24),
                offset: point(px(0.), px(1.)),
                blur_radius: px(3.),
                spread_radius: px(0.),
                inset: false,
            }])
            .with_spring(
                (self.id.clone(), "thumb"),
                SpringAnimation::new(SpringConfig::new(560., 34., 1.)).to(px(if checked {
                    TRAVEL
                } else {
                    0.
                })),
                |thumb, offset| thumb.ml(offset),
            );
        let switch = div()
            .id(self.id)
            .debug_selector(move || selector.to_string())
            .role(Role::Switch)
            .aria_label(self.label)
            .aria_toggled(if checked {
                Toggled::True
            } else {
                Toggled::False
            })
            .aria_disabled(self.disabled)
            .flex()
            .flex_none()
            .items_center()
            .w(px(WIDTH))
            .h(px(HEIGHT))
            .p(px(PAD))
            .rounded_full()
            .bg(track)
            .map(|switch| match self.disabled {
                true => switch.opacity(DISABLED).cursor_not_allowed(),
                false => switch.cursor_pointer(),
            })
            .child(thumb);
        if self.disabled {
            return switch;
        }
        let on_click = self.on_toggle.map(|on_toggle| {
            Box::new(move |_: &ClickEvent, window: &mut Window, cx: &mut App| {
                on_toggle(!checked, window, cx);
            }) as _
        });
        pressable(focusable(switch, Vec::new(), ring), on_click)
    }
}
