//! Opens Settings from anywhere: a control asks for a page, and the main
//! view, which owns the overlay, opens it there.

use gpui_kit::*;

use super::Page;

/// The page last asked for. Setting it, even to the same page, is the ask.
pub(in crate::components) struct SettingsDoor(Page);

impl Global for SettingsDoor {}

impl SettingsDoor {
    pub(in crate::components) fn open_screen_share(cx: &mut App) {
        cx.set_global(Self(Page::ScreenShare));
    }

    pub(in crate::components) fn page(cx: &App) -> Option<Page> {
        cx.try_global::<Self>().map(|door| door.0)
    }
}
