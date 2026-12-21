use std::rc::Rc;

use gpui_kit::component::{
    h_flex,
    slider::{Slider as KitSlider, SliderEvent, SliderState},
};
use gpui_kit::*;

use lemon_theme::tokens::{ControlSize, TextSize, Tokens};

pub fn slider(state: &Entity<SliderState>, label: impl Into<SharedString>) -> KitSlider {
    KitSlider::new(state).accessibility_label(label)
}

pub fn readout(text: impl Into<SharedString>, cx: &App) -> Div {
    div()
        .flex_none()
        .w(px(40.))
        .text_right()
        .text_size(TextSize::Body)
        .font_weight(FontWeight::MEDIUM)
        .text_color(Tokens::get(cx).ink_muted)
        .child(text.into())
}

type OnChange = Rc<dyn Fn(u8, &mut App)>;

#[derive(IntoElement)]
pub struct PercentSlider {
    key: SharedString,
    label: SharedString,
    percent: u8,
    max: u8,
    on_change: OnChange,
}

impl PercentSlider {
    pub fn new(
        key: impl Into<SharedString>,
        label: impl Into<SharedString>,
        percent: u8,
        on_change: impl Fn(u8, &mut App) + 'static,
    ) -> Self {
        Self {
            key: key.into(),
            label: label.into(),
            percent,
            max: 100,
            on_change: Rc::new(on_change),
        }
    }

    pub fn max(mut self, max: u8) -> Self {
        self.max = max;
        self
    }
}

struct Dragged {
    slider: Entity<SliderState>,
    percent: u8,
    on_change: OnChange,
    _changes: Subscription,
}

impl RenderOnce for PercentSlider {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let Self {
            key,
            label,
            percent,
            max,
            on_change,
        } = self;
        let state = window.use_keyed_state(key.clone(), cx, |_, cx| {
            let slider = cx.new(|_| {
                SliderState::new()
                    .min(0.)
                    .max(f32::from(max))
                    .step(1.)
                    .default_value(f32::from(percent))
            });
            let changes = cx.subscribe(&slider, |this: &mut Dragged, _, event, cx| {
                let (SliderEvent::Change(value) | SliderEvent::Release(value)) = event;
                let next = value.end().round() as u8;
                if this.percent != next {
                    this.percent = next;
                    this.on_change.clone()(next, cx);
                    cx.notify();
                }
            });
            Dragged {
                slider,
                percent,
                on_change: on_change.clone(),
                _changes: changes,
            }
        });
        let slider = state.update(cx, |state, _| {
            state.percent = percent;
            state.on_change = on_change;
            state.slider.clone()
        });
        slider.update(cx, |slider, cx| {
            if slider.value().end().round() != f32::from(percent) {
                slider.set_value(f32::from(percent), window, cx);
            }
        });
        h_flex()
            .w_full()
            .h(ControlSize::Medium.height())
            .items_center()
            .gap(px(10.))
            .child(div().flex_1().min_w_0().child(self::slider(&slider, label)))
            .child(readout(format!("{percent}%"), cx))
    }
}
