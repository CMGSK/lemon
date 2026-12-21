use gpui_kit::*;

use super::layout::matches_query;
use crate::settings::AppSettings;
use lemon_components::card::{Card, SettingRow};
use lemon_components::choice::Switch;

pub(super) fn sections(query: &str, cx: &App) -> Vec<AnyElement> {
    let terms = [
        "advanced",
        "metrics",
        "fps",
        "frame",
        "frametime",
        "performance",
        "hud",
        "overlay",
        "profiler",
    ];
    if !matches_query(query, &terms) {
        return Vec::new();
    }
    let metrics = Switch::new(
        "settings-metrics",
        "Frame metrics",
        AppSettings::get(cx).metrics,
    )
    .on_toggle(|enabled, _, cx| AppSettings::update(cx, |s| s.metrics = enabled));
    let card = Card::new().title("Diagnostics").row(
        SettingRow::new("Frame metrics", metrics)
            .description("Show a floating FPS and frame-time overlay."),
    );
    vec![card.into_any_element()]
}
