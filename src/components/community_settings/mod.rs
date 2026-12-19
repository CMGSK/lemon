//! Community settings: a page that takes the window like Settings does, its
//! sidebar on the window frost and the open page on a sheet.

mod emoji;

use std::time::Duration;

use gpui_kit::assets::IconName;
use gpui_kit::component::{h_flex, v_flex};
use gpui_kit::*;

use crate::components::modal_overlay::{Entrance, OverlayCloseRequested};
use crate::components::settings_overlay::layout;
use crate::components::user_avatar::{AvatarSource, UserAvatar};
use crate::design::glide::Glide;
use crate::design::motion;
use crate::design::tokens::{Radius, Tokens};
pub(super) use emoji::{Access, EmojiPage};

/// The community the settings belong to, as the sidebar shows it.
pub(super) struct Community {
    pub name: SharedString,
    pub icon: Option<SharedString>,
}

pub(super) struct CommunitySettings {
    focus: FocusHandle,
    community: Community,
    emoji: Entity<EmojiPage>,
    scroll: ScrollHandle,
    entrance: Entrance,
}

impl EventEmitter<OverlayCloseRequested> for CommunitySettings {}

impl CommunitySettings {
    pub(super) fn new(focus: FocusHandle, community: Community, emoji: Entity<EmojiPage>) -> Self {
        Self {
            focus,
            community,
            emoji,
            scroll: ScrollHandle::new(),
            entrance: Entrance::new(Duration::from_millis(180)),
        }
    }

    fn render_sidebar(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let t = Tokens::get(cx);
        let (ink, faint, ctrl_r) = (t.ink, t.ink_faint, t.radius(Radius::Control));
        let icon = self.community.icon.clone().map(|still| AvatarSource {
            still,
            animated: None,
        });
        let identity = h_flex()
            .h(px(52.))
            .px(px(8.))
            .gap(px(10.))
            .child(UserAvatar::new(self.community.name.clone(), icon).size(px(36.)))
            .child(
                v_flex()
                    .flex_1()
                    .min_w_0()
                    .gap(px(1.))
                    .child(
                        div()
                            .truncate()
                            .text_size(px(14.))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(ink)
                            .child(self.community.name.clone()),
                    )
                    .child(
                        div()
                            .text_size(px(12.))
                            .text_color(faint)
                            .child("Community settings"),
                    ),
            );

        let glide = Glide::new();
        let items = vec![
            layout::nav_heading("Expressions", cx).into_any_element(),
            layout::nav_item(
                "community-nav-emoji",
                IconName::FaceSlightlySmiling,
                "Emoji",
                true,
                &glide,
                cx,
            )
            .into_any_element(),
        ];
        let nav = glide.track(v_flex().gap(px(2.)), "community-nav", 0, ctrl_r, cx, items);

        layout::sidebar()
            .child(layout::back_to_chats(cx))
            .child(identity)
            .child(div().flex_1().min_h_0().child(nav))
    }
}

impl Render for CommunitySettings {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let entrance = self.entrance.progress(window, cx);
        let shown =
            motion::presence("community-page", true, motion::STANDARD, window, cx).unwrap_or(1.);
        let header = layout::page_header(
            "Emoji",
            "Custom emoji everyone in this community can use.",
            cx,
        );
        let content = layout::page_body(
            "community-body",
            &self.scroll,
            shown,
            [
                header.into_any_element(),
                self.emoji.clone().into_any_element(),
            ],
        );
        let sidebar = self.render_sidebar(cx).into_any_element();
        let frame = div().id("community-settings").track_focus(&self.focus);
        layout::window_page(
            "community-settings",
            frame,
            &self.focus,
            entrance,
            sidebar,
            content,
            cx,
        )
    }
}
