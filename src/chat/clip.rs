use gpui_kit::SharedString;

pub use crate::media::player::Playback;

use super::picture::Picture;

#[derive(Clone, Debug, PartialEq)]
pub struct Clip {
    pub url: SharedString,
    pub still: Picture,
    pub mode: Playback,
    pub page: Option<SharedString>,
}
