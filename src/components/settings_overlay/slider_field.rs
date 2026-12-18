use gpui_kit::component::{
    h_flex,
    slider::{Slider, SliderEvent, SliderState},
};
use gpui_kit::*;

use super::FIELD_WIDTH;
use super::layout::reset_button;
use crate::design::tokens::Tokens;

pub(super) struct SliderSpec {
    pub(super) key: &'static str,
    pub(super) label: SharedString,
    pub(super) max: u8,
    pub(super) default: u8,
}

/// Picks a percentage up to `spec.max`, with an accent slider, crisp percentage
/// readout, and a reset icon whenever it differs from `spec.default`.
pub(super) fn slider_field(
    spec: SliderSpec,
    value: impl Fn(&App) -> u8 + Copy + 'static,
    set_value: impl Fn(u8, &mut App) + Copy + 'static,
    window: &mut Window,
    cx: &mut App,
) -> AnyElement {
    let SliderSpec {
        key,
        label,
        max,
        default,
    } = spec;
    let state = window.use_keyed_state(SharedString::from(key), cx, |_, cx| {
        let slider = cx.new(|_| SliderState::new().min(0.).max(f32::from(max)).step(1.));
        let changes = cx.subscribe(&slider, move |_, _, event: &SliderEvent, cx| {
            let (SliderEvent::Change(range) | SliderEvent::Release(range)) = event;
            let next = range.end().round() as u8;
            if value(cx) != next {
                set_value(next, cx);
            }
        });
        (slider, changes)
    });
    let slider = state.read(cx).0.clone();
    let percent = value(cx);
    slider.update(cx, |slider, cx| {
        if slider.value().end().round() != f32::from(percent) {
            slider.set_value(f32::from(percent), window, cx);
        }
    });

    let reset = reset_button(
        SharedString::from(format!("{key}-reset")),
        percent != default,
        cx,
        move |_, cx| set_value(default, cx),
    );
    let t = Tokens::get(cx);
    h_flex()
        .items_center()
        .gap(px(8.))
        .children(reset)
        .child(
            h_flex()
                .w(FIELD_WIDTH)
                .max_w_full()
                .gap(px(12.))
                .items_center()
                .child(Slider::new(&slider).accessibility_label(label))
                .child(
                    h_flex()
                        .flex_none()
                        .w(px(42.))
                        .justify_end()
                        .text_size(px(13.))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(t.ink_muted)
                        .child(format!("{percent}%")),
                ),
        )
        .into_any_element()
}
