//! Unicode emoji as Fluxer shows them: SVG images from its CDN in message
//! content, and the system color emoji font, through Chromium, elsewhere.
mod cdn;
mod font;
mod glyph;
mod pixels;
mod segment;
mod store;

pub use cdn::{Svg, image as svg, set_cdn};
pub use glyph::Metrics;
pub use segment::{Segment, message_segments, segments};
pub use store::{image, init, metrics};
