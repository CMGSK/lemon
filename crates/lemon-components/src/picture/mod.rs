mod animated;
mod fit;
mod sized;

pub use animated::{frame, still};
pub use fit::{Placement, magnify_at, place};
pub use sized::{SizedImage, sized, wanted_pixels};
