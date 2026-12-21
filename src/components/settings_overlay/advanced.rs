//! Tools for looking under the hood: things most people never need.

use gpui_kit::*;

use super::layout::{matches_query, row, section};
use crate::settings::AppSettings;
use lemon_theme::controls::toggle_switch;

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
    let metrics = toggle_switch(
        "settings-metrics",
        AppSettings::get(cx).metrics,
        cx,
        |enabled, _, cx| AppSettings::update(cx, |s| s.metrics = enabled),
    );
    let rows = vec![
        row(
            "Frame metrics",
            Some("Show a floating FPS and frame-time overlay."),
            metrics,
            cx,
        )
        .into_any_element(),
    ];
    vec![section(Some("Diagnostics"), rows, cx)]
}
