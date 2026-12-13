mod call_controls;
pub mod channel_list;
pub mod chat;
mod context_menu;
pub mod emoji_text;
mod friends;
pub mod guild_rail;
mod image_preview_overlay;
pub mod link_color;
mod loadable;
pub mod login;
pub mod main_view;
mod member_list;
mod modal_overlay;
mod mute_buttons;
mod noise_suppression_button;
mod presence;
mod presence_avatar;
mod profile_card;
mod profile_trigger;
mod settings_overlay;
mod share_settings_menu;
pub(crate) mod sign_out_button;
mod stream_stats;
#[cfg(target_os = "linux")]
mod stream_surface;
mod stream_volume;
pub mod theme_toggle;
pub mod user_avatar;
mod user_panel;
mod video_overlay;
mod voice_member_card;
mod voice_members;
pub mod voice_view;
mod window_focus;

use gpui_kit::{App, ClickEvent, Window};

pub type ClickHandler = Box<dyn Fn(&ClickEvent, &mut Window, &mut App) + 'static>;
