//! Tools for looking under the hood: things most people never need.

use gpui_kit::component::menu::{DropdownMenu as _, PopupMenuItem};
use gpui_kit::*;

use super::layout::{dropdown, field, field_slot, matches_query, row, section};
use crate::design::switch::toggle_switch;
use crate::logging::LogLevel;
use crate::settings::AppSettings;

pub(super) fn sections(query: &str, cx: &App) -> Vec<AnyElement> {
    let metric_terms = [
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
    let mut rows = Vec::new();
    if matches_query(query, &metric_terms) {
        let metrics = toggle_switch(
            "settings-metrics",
            AppSettings::get(cx).metrics,
            cx,
            |enabled, _, cx| AppSettings::update(cx, |s| s.metrics = enabled),
        );
        rows.push(
            row(
                "Frame metrics",
                Some("Show a floating FPS and frame-time overlay."),
                metrics,
                cx,
            )
            .into_any_element(),
        );
    }
    if matches_query(
        query,
        &[
            "advanced",
            "diagnostics",
            "log level",
            "logging",
            "severity",
        ],
    ) || LogLevel::ALL
        .iter()
        .any(|&level| matches_query(query, &[label(level)]))
    {
        rows.push(log_level_row(cx).into_any_element());
    }
    if rows.is_empty() {
        Vec::new()
    } else {
        vec![section(Some("Diagnostics"), rows, cx)]
    }
}

fn log_level_row(cx: &App) -> Div {
    let current = AppSettings::log_level(cx);
    let menu = dropdown("settings-log-level", label(current).into()).dropdown_menu_with_anchor(
        Anchor::TopRight,
        move |menu, _, _| {
            LogLevel::ALL.into_iter().fold(menu, |menu, level| {
                menu.item(
                    PopupMenuItem::new(label(level))
                        .checked(level == current)
                        .on_click(move |_, _, cx| {
                            AppSettings::set_log_level(cx, level);
                        }),
                )
            })
        },
    );
    row(
        "Log level",
        Some("Write messages at this severity and above to the log file."),
        field(cx).child(field_slot().child(menu)),
        cx,
    )
}

fn label(level: LogLevel) -> &'static str {
    match level {
        LogLevel::Off => "Off",
        LogLevel::Error => "Error",
        LogLevel::Warn => "Warning",
        LogLevel::Info => "Info",
        LogLevel::Debug => "Debug",
        LogLevel::Trace => "Trace",
    }
}
