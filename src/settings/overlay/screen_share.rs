use gpui_kit::*;

use super::layout::matches_query;
use crate::settings::AppSettings;
use crate::stream::quality::Knob;
use crate::stream::share_caps::{Caps, DisplayCaps};
use lemon_components::card::{Card, SettingRow};

pub(super) fn sections(query: &str, window: &Window, cx: &App) -> Vec<AnyElement> {
    let terms = [
        "voice",
        "video",
        "screen",
        "share",
        "stream",
        "quality",
        "resolution",
        "frame rate",
        "fps",
        "encoder",
        "codec",
    ];
    if !matches_query(query, &terms) {
        return Vec::new();
    }
    let wish = AppSettings::get(cx).stream;
    let caps = Caps {
        server: None,
        display: DisplayCaps::probe(window, cx),
    };
    let rows = Knob::ALL.map(|knob| {
        SettingRow::new(knob.label(), knob.picker(wish, caps, false))
            .description(knob.description())
            .into_any_element()
    });
    vec![Card::new().title("Quality").rows(rows).into_any_element()]
}
