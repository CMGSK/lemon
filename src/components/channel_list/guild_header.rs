use gpui_kit::*;

use crate::components::emoji_text::EmojiText;
use crate::design::tokens::{Radius, Tokens};
use crate::design::window_chrome::drag_region;

/// The open server's name, straight on the window frost, over its banner
/// when it has one. Both drag the window.
#[derive(IntoElement)]
pub struct GuildHeader {
    name: SharedString,
    banner: Option<SharedString>,
}

impl GuildHeader {
    pub fn new(name: SharedString, banner: Option<SharedString>) -> Self {
        Self { name, banner }
    }
}

impl RenderOnce for GuildHeader {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        let t = Tokens::get(cx);
        let title = div()
            .h(px(52.))
            .px(px(12.))
            .flex()
            .items_center()
            .text_size(px(16.))
            .font_weight(FontWeight::SEMIBOLD)
            .truncate()
            .child(EmojiText::new(self.name));
        let header = drag_region(div().id("guild-header")).flex_none();
        let Some(banner) = self.banner else {
            return header.text_color(t.ink).child(title);
        };
        let card_r = t.radius(Radius::Card);
        header.px(px(6.)).pt(px(6.)).child(
            div()
                .relative()
                .h(px(128.))
                .rounded(card_r)
                .overflow_hidden()
                .shadow(vec![t.edge()])
                .child(
                    img(banner)
                        .id("guild-banner")
                        .size_full()
                        .rounded(card_r)
                        .object_fit(ObjectFit::Cover),
                )
                .child(
                    title
                        .absolute()
                        .top_0()
                        .left_0()
                        .right_0()
                        .text_color(white())
                        .bg(linear_gradient(
                            180.,
                            linear_color_stop(black().opacity(0.55), 0.),
                            linear_color_stop(black().opacity(0.), 1.),
                        )),
                ),
        )
    }
}
