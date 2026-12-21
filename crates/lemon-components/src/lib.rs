//! Widgets Lemon draws everywhere: text with emoji and markup, avatars,
//! smooth scrolling, overlays and covers. They know the theme, never the chat
//! state or the client. Callers hand them what to show, such as image URLs.

pub mod avatar;
pub mod emoji;
pub mod markup;
pub mod muted_voice_cue;
pub mod overlay;
pub mod pane;
pub mod picture;
pub mod smooth_scroll;
pub mod text;
pub mod window;
