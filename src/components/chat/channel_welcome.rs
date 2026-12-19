//! What sits above a channel's first message.

use gpui_kit::*;

use crate::components::emoji_text::EmojiText;
use crate::design::tokens::Tokens;

/// The channel's name, large, over a line saying this is where it begins.
#[derive(IntoElement)]
pub struct ChannelWelcome {
    name: SharedString,
}

impl ChannelWelcome {
    pub fn new(name: SharedString) -> Self {
        Self { name }
    }
}

impl RenderOnce for ChannelWelcome {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        let t = Tokens::get(cx);
        div()
            .flex()
            .flex_col()
            .gap(px(6.))
            .px(px(28.))
            .pt_6()
            .pb_4()
            .child(
                div()
                    .text_size(px(24.))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(t.ink)
                    .child(EmojiText::new(format!("#{}", self.name))),
            )
            .child(
                div()
                    .text_size(px(14.))
                    .text_color(t.ink_muted)
                    .child(EmojiText::new(format!(
                        "This is the very beginning of #{}. Say hi!",
                        self.name
                    ))),
            )
    }
}
