//! Screen shares: what yours sends and how it is set up, and the streams you
//! watch, in the call grid or a picture-in-picture window.

pub(crate) mod pip;
pub(crate) mod presets;
pub(crate) mod quality;
pub(crate) mod share_caps;
pub(crate) mod share_menu;
pub(crate) mod share_split;
pub(crate) mod stats;
#[cfg(target_os = "linux")]
pub(crate) mod surface;
pub(crate) mod video;
#[cfg(target_os = "linux")]
pub(crate) mod video_surface;
pub(crate) mod volume;
