//! How screen shares look, for every call. A call lowers what its server
//! doesn't allow, so only what your displays can't show is locked here.

use gpui_kit::*;

use super::layout::{matches_query, row, section};
use crate::components::share_caps::{Caps, DisplayCaps};
use crate::components::stream_quality::Knob;
use crate::settings::AppSettings;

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
        row(
            knob.label(),
            Some(knob.description()),
            knob.picker(wish, caps, false, cx),
            cx,
        )
        .into_any_element()
    });
    vec![section(Some("Quality"), rows.into(), cx)]
}
