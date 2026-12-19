use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use crate::components::emoji_text::EmojiText;
use crate::design::tokens::{HEADER_HEIGHT, Tokens};
use crate::design::window_chrome::drag_region;

/// How tall the banner stands while the channel list rests at the top.
const BANNER_HEIGHT: f32 = 96.;

/// The open server's name at the top of the sidebar panel, over its banner
/// when it has one. Both drag the window. The banner folds to the header
/// height once the channels scroll, so the name lines up with the pane
/// header beside it.
#[derive(IntoElement)]
pub struct GuildHeader {
    name: SharedString,
    banner: Option<SharedString>,
    folded: bool,
}

impl GuildHeader {
    pub fn new(name: SharedString, banner: Option<SharedString>) -> Self {
        Self {
            name,
            banner,
            folded: false,
        }
    }

    pub fn folded(mut self, folded: bool) -> Self {
        self.folded = folded;
        self
    }
}

impl RenderOnce for GuildHeader {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        let t = Tokens::get(cx);
        let title = div()
            .h(px(HEADER_HEIGHT))
            .px(px(14.))
            .flex()
            .items_center()
            .text_size(px(15.))
            .font_weight(FontWeight::SEMIBOLD)
            .truncate()
            .child(EmojiText::new(self.name));
        let header = drag_region(div().id("guild-header")).flex_none();
        let Some(banner) = self.banner else {
            return header
                .text_color(t.ink)
                .border_b_1()
                .border_color(t.hairline)
                .child(title);
        };
        let height = if self.folded {
            HEADER_HEIGHT
        } else {
            BANNER_HEIGHT
        };
        header.child(
            div()
                .relative()
                .h(px(height))
                .overflow_hidden()
                .child(
                    img(banner)
                        .id("guild-banner")
                        .size_full()
                        .object_fit(ObjectFit::Cover),
                )
                // Darkens toward the name, so it reads on any banner.
                .child(div().absolute().inset_0().bg(linear_gradient(
                    0.,
                    linear_color_stop(black().opacity(0.72), 0.),
                    linear_color_stop(black().opacity(0.), 0.85),
                )))
                .child(
                    title
                        .absolute()
                        .bottom_0()
                        .left_0()
                        .right_0()
                        .text_color(white())
                        .when(!self.folded, |title| title.h(px(40.))),
                ),
        )
    }
}
