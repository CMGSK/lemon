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
        "frame time",
        "performance",
        "hud",
        "overlay",
        "profiler",
    ];
    if !matches_query(query, &terms) {
        return Vec::new();
    }
    let on = AppSettings::get(cx).metrics;
    let switch = Switch::new("settings-metrics", "Performance overlay", on)
        .on_toggle(|on, _, cx| AppSettings::update(cx, |s| s.metrics = on));
    let row = SettingRow::new("Performance overlay", switch)
        .description("Shows FPS, late frames, CPU and GPU use, and slow moments.");
    vec![Card::new().row(row).into_any_element()]
}
