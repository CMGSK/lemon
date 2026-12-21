//! Small pieces many views share: click and hover handlers, avatars with
//! presence, and values still loading.

pub(crate) mod loadable;
pub(crate) mod presence_avatar;

use gpui_kit::{App, ClickEvent, Window};

pub type ClickHandler = Box<dyn Fn(&ClickEvent, &mut Window, &mut App) + 'static>;
pub type HoverHandler = Box<dyn Fn(&bool, &mut Window, &mut App) + 'static>;

/// What an avatar or banner widget draws for an image Fluxer serves.
pub(crate) fn avatar_source(
    urls: fluxer_client::ImageUrls,
) -> lemon_components::avatar::AvatarSource {
    lemon_components::avatar::AvatarSource {
        still: urls.still.into(),
        animated: urls.animated.map(Into::into),
    }
}
