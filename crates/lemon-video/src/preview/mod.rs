//! Small still images of our share: pixels for the self view and a JPEG for
//! the stream preview others see before they join.

mod jpeg;
pub(crate) mod pixels;

pub use jpeg::preview_jpeg;
pub use pixels::PreviewConverter;
