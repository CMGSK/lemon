use gpui_kit::*;

use crate::components::emoji_text::EmojiText;
use crate::design::motion;
use crate::design::tokens::{HEADER_HEIGHT, Tokens};
use crate::design::window_chrome::drag_region;

/// How tall the banner stands while the channel list rests at the top.
const BANNER_HEIGHT: f32 = 96.;
/// How tall the name's row stands at the banner's foot while it is open.
const TITLE_OPEN_HEIGHT: f32 = 40.;

/// The open server's name at the top of the sidebar panel, over its banner
/// when it has one. Both drag the window. The banner folds to the header
/// height once the channels scroll, so the name lines up with the pane
/// header beside it, easing between the two heights.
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
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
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
        // Keyed by the banner, so another server's opens at its own height.
        let open = motion::ease(
            ElementId::Name(banner.clone()),
            !self.folded,
            motion::EXPRESSIVE,
            window,
            cx,
        );
        let height = HEADER_HEIGHT + (BANNER_HEIGHT - HEADER_HEIGHT) * open;
        let title_height = HEADER_HEIGHT + (TITLE_OPEN_HEIGHT - HEADER_HEIGHT) * open;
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
                        .h(px(title_height)),
                ),
        )
    }
}
