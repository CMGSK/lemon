mod attachment_tray;
mod author_line;
#[cfg(test)]
mod bench;
mod channel_view;
mod channel_welcome;
mod clip;
mod clip_controls;
mod clip_frame;
pub(crate) mod clipboard;
mod composer;
mod composer_markdown;
mod content;
mod day_divider;
pub(crate) mod delete_confirm;
mod draft_attachment;
mod embed;
mod embed_card;
mod embed_media;
mod external_video;
mod gif_badge;
mod history_pill;
mod hover_link;
mod hover_scope;
mod hover_toolbar;
mod image_preview;
mod lemon_phrase;
pub(crate) mod link_rewrite;
#[cfg(test)]
mod live_tests;
pub(crate) mod markdown;
#[cfg(test)]
pub(crate) mod markup_bench;
mod mention;
mod mention_completion;
mod mention_picker;
mod mention_query;
pub(crate) mod mention_target;
mod message_row;
mod picture;
mod picture_frame;
mod play_button;
mod quote_continue;
pub(crate) mod react_actions;
pub(crate) mod reaction_bar;
mod reaction_toggles;
mod reactions;
mod row_arrival;
mod row_gap;
mod row_motion;
mod scrub_track;
mod send_queue;
mod theater;
mod timeline;
mod tray_physics;
mod watched_clip;
mod zoom_origin;

pub(crate) const BODY_TEXT: gpui_kit::Pixels = gpui_kit::px(14.5);

pub use channel_view::{
    ChannelView, DeleteRequested, LemonWish, NewestPage, ReactionPickRequested, Typed, newest_page,
};
pub use image_preview::ImagePreview;
pub use mention_completion::MentionContext;
pub use send_queue::{SendFinished, SendQueue};
pub use theater::{Stage, Theater};
pub use timeline::Author;
pub use watched_clip::WatchedClip;

#[cfg(test)]
pub(crate) use clip::Clip;
#[cfg(test)]
pub(crate) use clip_frame::ClipFrame;
#[cfg(test)]
pub(crate) use picture::Picture;
#[cfg(test)]
pub(crate) use timeline::bench_prepend_pages;
