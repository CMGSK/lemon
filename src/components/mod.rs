mod call_controls;
pub mod channel_list;
pub mod chat;
mod community_settings;
mod context_menu;
mod delete_confirm;
mod dock;
mod emoji_picker;
mod friends;
pub mod guild_rail;
mod image_preview_overlay;
pub mod lemon_flood;
pub mod lemon_juice;
mod loadable;
pub mod login;
pub mod main_view;
pub mod markdown;
mod member_drawer;
mod member_list;
pub(crate) mod perf_hud;
mod presence_avatar;
mod profile_card;
mod profile_trigger;
mod react_actions;
mod server_emotes;
mod settings_overlay;
mod seven_tv;
mod share_caps;
mod share_menu;
mod share_split;
pub mod sidebar_resize;
pub(crate) mod sign_out_button;
mod stream_pip;
mod stream_presets;
mod stream_quality;
mod stream_stats;
#[cfg(target_os = "linux")]
mod stream_surface;
mod stream_video;
mod stream_volume;
mod user_dock;
mod video_overlay;
mod voice_lobby;
mod voice_member_card;
mod voice_members;
mod voice_panel;
pub mod voice_view;

use gpui_kit::{App, ClickEvent, Window};

pub type ClickHandler = Box<dyn Fn(&ClickEvent, &mut Window, &mut App) + 'static>;
pub type HoverHandler = Box<dyn Fn(&bool, &mut Window, &mut App) + 'static>;

/// What an avatar or banner widget draws for an image Fluxer serves.
pub(crate) fn avatar_source(
    urls: fluxer_client::ImageUrls,
) -> lemon_components::user_avatar::AvatarSource {
    lemon_components::user_avatar::AvatarSource {
        still: urls.still.into(),
        animated: urls.animated.map(Into::into),
    }
}
