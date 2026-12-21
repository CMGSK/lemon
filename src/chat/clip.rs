use gpui_kit::SharedString;

pub use crate::media::player::Playback;

use super::picture::Picture;

/// A video or gifv that plays in place, in the box its still was sized for.
#[derive(Clone, Debug, PartialEq)]
pub struct Clip {
    /// The media file itself.
    pub url: SharedString,
    pub still: Picture,
    pub mode: Playback,
    /// Where the clip opens in a browser.
    pub page: Option<SharedString>,
}
