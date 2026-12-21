mod cdn;
mod font;
mod glyph;
mod pixels;
mod raster;
mod segment;
mod store;

use gpui_kit::{App, Global};

pub use cdn::{Svg, image as svg, set_cdn};
pub use font::EmojiFont;
pub use glyph::EmojiGlyph;
pub use raster::Metrics;
pub use segment::{Segment, may_contain_emoji, message_segments, segments};
pub use store::init;
pub use store::{image, metrics, metrics_epoch, metrics_for_size};

#[derive(Default)]
struct Refresh {
    scheduled: bool,
}

impl Global for Refresh {}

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
