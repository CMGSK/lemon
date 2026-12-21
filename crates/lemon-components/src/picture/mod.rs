//! Pictures: animated GIF and WebP frames from the image cache, and where the
//! viewer places a picture in the window.

mod animated;
mod fit;

pub use animated::{frame, still};
pub use fit::{Placement, magnify_at, place};
