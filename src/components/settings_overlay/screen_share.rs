//! How screen shares look, for every call. A call lowers what its server
//! doesn't allow, so every choice is open here.

use gpui_kit::*;

use super::layout::{matches_query, row, section};
use crate::components::stream_quality::Knob;
use crate::settings::AppSettings;

pub(super) fn sections(query: &str, cx: &App) -> Vec<AnyElement> {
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
    let rows = Knob::ALL.map(|knob| {
        row(
            knob.label(),
            Some(knob.description()),
            knob.picker(wish, None, false, cx),
            cx,
        )
        .into_any_element()
    });
    vec![section(Some("Quality"), rows.into(), cx)]
}
