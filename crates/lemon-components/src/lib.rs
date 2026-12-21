//! Widgets Lemon draws everywhere: text with emoji and markup, avatars,
//! smooth scrolling, overlays and covers. They know the theme, never the chat
//! state or the client. Callers hand them what to show, such as image URLs.

pub mod animated_image;
pub mod aurora;
pub mod avatar_tint;
pub mod emoji;
pub mod emoji_glyph;
pub mod emoji_text;
pub mod image_fit;
pub mod link_color;
pub mod markup;
pub mod modal_overlay;
pub mod muted_voice_cue;
pub mod page_cover;
pub mod pane_header;
pub mod smooth_scroll;
pub mod unhandled_shortcut;
pub mod user_avatar;
pub mod window_focus;
