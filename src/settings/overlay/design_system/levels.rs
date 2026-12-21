use gpui_kit::*;

use super::example::{Example, held};
use super::group::Group;
use crate::settings::overlay::layout::field_slot;
use lemon_components::meter::Meter;
use lemon_components::slider::PercentSlider;

pub(super) const GROUP: Group = Group {
    title: "Sliders and meters",
    terms: &["volume", "percent", "progress", "level"],
    examples,
};

fn examples(window: &mut Window, cx: &mut App) -> Vec<AnyElement> {
    let (volume, set_volume) = held("design-volume", 60_u8, window, cx);
    let (boost, set_boost) = held("design-boost", 120_u8, window, cx);
    vec![
        Example::new("Slider")
            .note("Drag, or focus it and use the arrow keys.")
            .child(field_slot(PercentSlider::new(
                "design-volume-slider",
                "Volume",
                volume,
                set_volume,
            )))
            .child(field_slot(
                PercentSlider::new("design-boost-slider", "Boosted volume", boost, set_boost)
                    .max(200),
            ))
            .into_any_element(),
        Example::new("Meter")
            .note("Turns red when it is full.")
            .stacked()
            .child(Meter::new("Emoji slots", 32, 50))
            .child(Meter::new("Emoji slots", 50, 50))
            .into_any_element(),
    ]
}
