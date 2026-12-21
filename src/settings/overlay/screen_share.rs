use gpui_kit::*;

use super::layout::matches_query;
use crate::settings::AppSettings;
use crate::stream::presets;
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
        "preset",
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
    let knob = |knob: Knob| SettingRow::new(knob.label(), knob.picker(wish, caps, false));
    let card = Card::new()
        .row(SettingRow::new("Preset", presets::picker(wish, caps)))
        .row(knob(Knob::Resolution))
        .row(knob(Knob::FrameRate))
        .row(knob(Knob::Encoder).description("AV1 and VP9 look sharper at the same bandwidth."));
    vec![card.into_any_element()]
}
