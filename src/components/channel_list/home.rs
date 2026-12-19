//! The sidebar while Home is open: the way to your friends, and where direct
//! messages will be listed.

use gpui_kit::assets::IconName;
use gpui_kit::component::Icon;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use super::channel_row::HOME_ROW_HEIGHT;
use super::guild_header::GuildHeader;
use crate::components::ClickHandler;
use crate::design::surface::capsule;
use crate::design::tokens::{Radius, Tokens};

#[derive(IntoElement)]
pub(super) struct HomeSidebar {
    pub friends: bool,
    pub conversations: AnyElement,
    pub empty: bool,
    pub on_friends: ClickHandler,
}

impl RenderOnce for HomeSidebar {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        let t = Tokens::get(cx);
        let friends = div()
            .id("home-friends")
            .when(self.friends, |row| capsule(row, cx))
            .when(!self.friends, |row| row.hover(move |row| row.bg(t.hover)))
            .flex()
            .items_center()
            .h(px(HOME_ROW_HEIGHT))
            .px(px(10.))
            .gap(px(10.))
            .rounded(t.radius(Radius::Control))
            .text_color(t.ink)
            .cursor_pointer()
            .child(Icon::new(IconName::Users).size(px(18.)).flex_none())
            .child(
                div()
                    .text_size(px(16.))
                    .line_height(px(22.))
                    .font_weight(FontWeight::SEMIBOLD)
                    .child("Friends"),
            )
            .on_click(self.on_friends);
        let heading = div()
            .px(px(16.))
            .pt(px(16.))
            .pb(px(4.))
            .text_size(px(12.))
            .line_height(px(18.))
            .font_weight(FontWeight::SEMIBOLD)
            .text_color(t.ink_faint)
            .child("Direct messages");
        let empty = div()
            .px(px(16.))
            .text_size(px(13.))
            .text_color(t.ink_faint)
            .child("None yet.");
        div()
            .size_full()
            .flex()
            .flex_col()
            .child(GuildHeader::new("Home".into(), None))
            .child(div().pt(px(10.)).px(px(6.)).child(friends))
            .child(heading)
            .child(
                div()
                    .id("home-conversations")
                    .min_h_0()
                    .flex_1()
                    .overflow_y_scroll()
                    .when(self.empty, |list| list.child(empty))
                    .child(self.conversations),
            )
    }
}
