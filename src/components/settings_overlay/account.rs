use gpui_kit::component::{
    Sizable as _, StyledExt as _,
    button::Button,
    h_flex,
    setting::{SettingGroup, SettingItem, SettingPage},
};
use gpui_kit::*;

use crate::components::chat::Author;
use crate::components::sign_out_button::SignOutButton;
use crate::components::user_avatar::UserAvatar;

const TITLE: &str = "Account";

pub(super) fn page(user: Author, sign_out: Entity<SignOutButton>) -> SettingPage {
    SettingPage::new(TITLE).group(
        SettingGroup::new()
            .item(SettingItem::render(move |_, _, _| profile(&user)).keywords([TITLE, "Profile"]))
            .item(
                SettingItem::render(move |_, _, _| sign_out.clone())
                    .keywords([TITLE, "Sign Out", "Log Out"]),
            ),
    )
}

fn profile(user: &Author) -> Div {
    h_flex()
        .gap_3()
        .child(UserAvatar::new(user.name.clone(), user.avatar.clone()))
        .child(
            div()
                .flex_1()
                .min_w_0()
                .truncate()
                .font_semibold()
                .child(user.name.clone()),
        )
        .child(
            Button::new("edit-settings-profile")
                .outline()
                .small()
                .label("Edit")
                .tab_stop(false),
        )
}
