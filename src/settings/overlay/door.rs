use gpui_kit::*;

use super::Page;

pub(crate) struct SettingsDoor(Page);

impl Global for SettingsDoor {}

impl SettingsDoor {
    pub(crate) fn open_screen_share(cx: &mut App) {
        cx.set_global(Self(Page::ScreenShare));
    }

    pub(crate) fn page(cx: &App) -> Option<Page> {
        cx.try_global::<Self>().map(|door| door.0)
    }
}
