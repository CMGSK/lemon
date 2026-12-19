//! Unicode emoji as Fluxer shows them: SVG images from its static CDN in
//! message content, and the system color emoji font, through Chromium,
//! elsewhere.
mod cdn;
mod font;
mod glyph;
mod pixels;
mod segment;
mod store;

use gpui_kit::{App, Global};

pub use cdn::{Svg, image as svg, set_cdn};
#[cfg(test)]
pub(crate) use font::EmojiFont;
pub use font::FAMILY as FONT_FAMILY;
pub use glyph::Metrics;
pub use segment::{Segment, may_contain_emoji, message_segments, segments};
#[cfg(test)]
pub use store::init;
pub use store::{image, metrics, metrics_epoch, metrics_for_size};

#[derive(Default)]
struct Refresh {
    scheduled: bool,
}

impl Global for Refresh {}

/// Coalesces multiple emoji load/rasterize completions within the same
/// event-loop turn into a single window refresh.
pub(super) fn schedule_refresh(cx: &mut App) {
    let refresh = cx.default_global::<Refresh>();
    if refresh.scheduled {
        return;
    }
    refresh.scheduled = true;
    cx.defer(|cx| {
        if cx.has_global::<Refresh>() {
            cx.global_mut::<Refresh>().scheduled = false;
        }
        cx.refresh_windows();
    });
}
