use gpui_kit::component::{
    ActiveTheme as _, h_flex,
    setting::SettingField,
    slider::{Slider, SliderEvent, SliderState},
};
use gpui_kit::*;

use super::FIELD_WIDTH;

/// Picks a percentage up to `max`, as gpui-kit's settings have no slider.
pub(super) fn slider_field(
    label: SharedString,
    max: u8,
    default: u8,
    value: impl Fn(&App) -> u8 + Copy + 'static,
    set_value: impl Fn(u8, &mut App) + Copy + 'static,
) -> SettingField<SharedString> {
    SettingField::render(move |options, window, cx| {
        // Rows don't scope the state of what they draw, so it is kept by place.
        let key = format!(
            "slider-{}-{}-{}",
            options.page_ix(),
            options.group_ix(),
            options.item_ix()
        );
        let state = window.use_keyed_state(SharedString::from(key), cx, |_, cx| {
            let slider = cx.new(|_| SliderState::new().min(0.).max(f32::from(max)).step(1.));
            let changes = cx.subscribe(&slider, move |_, _, event: &SliderEvent, cx| {
                let (SliderEvent::Change(value) | SliderEvent::Release(value)) = event;
                set_value(value.end().round() as u8, cx);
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

        h_flex()
            .w(FIELD_WIDTH)
            .max_w_full()
            .gap_3()
            .child(Slider::new(&slider).accessibility_label(label.clone()))
            .child(
                h_flex()
                    .flex_none()
                    .w(px(40.))
                    .justify_end()
                    .text_sm()
                    .text_color(cx.theme().muted_foreground)
                    .child(format!("{percent}%")),
            )
    })
    .on_reset(
        move |cx| value(cx) != default,
        move |_, cx| set_value(default, cx),
    )
}
