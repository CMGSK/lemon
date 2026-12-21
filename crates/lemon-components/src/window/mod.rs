//! What a view needs to know about its window: whether it has focus, and
//! whether a key press went unhandled.

mod focus;
mod shortcut;

pub use focus::WindowFocus;
pub use shortcut::pressed_unhandled;
