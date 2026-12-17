use gpui_kit::component::{h_flex, v_flex};
use gpui_kit::*;

use super::layout::{matches_query, row, section};
use crate::components::chat::Author;
use crate::components::sign_out_button::SignOutButton;
use crate::components::user_avatar::UserAvatar;
use crate::design::tokens::Tokens;

pub(super) fn sections(
    user: &Author,
    sign_out: &Entity<SignOutButton>,
    query: &str,
    cx: &App,
) -> Vec<AnyElement> {
    let mut out = Vec::new();
    if matches_query(query, &["account", "profile", user.name.as_ref()]) {
        out.push(section(None, vec![profile(user, cx)], cx));
    }
    if matches_query(query, &["account", "session", "sign out", "log out"]) {
        out.push(section(
            Some("Session"),
            vec![
                row(
                    "Sign out",
                    Some("Disconnect this device and return to the login screen."),
                    sign_out.clone(),
                    cx,
                )
                .into_any_element(),
            ],
            cx,
        ));
    }
    out
}

fn profile(user: &Author, cx: &App) -> AnyElement {
    let t = Tokens::get(cx);
    h_flex()
        .w_full()
        .px(px(18.))
        .py(px(16.))
        .gap(px(14.))
        .items_center()
        .child(UserAvatar::new(user.name.clone(), user.avatar.clone()).size(px(48.)))
        .child(
            v_flex()
                .flex_1()
                .min_w_0()
                .gap(px(2.))
                .child(
                    div()
                        .truncate()
                        .text_size(px(16.))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(t.ink)
                        .child(user.name.clone()),
                )
                .child(
                    div()
                        .text_size(px(12.5))
                        .text_color(t.ink_muted)
                        .child("Signed in on this device"),
                ),
        )
        .into_any_element()
}
