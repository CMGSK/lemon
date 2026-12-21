//! What sits above a channel's first message.

use gpui_kit::*;

use crate::components::emoji_text::EmojiText;
use crate::design::tokens::Tokens;
use fluxer_client::ChannelKind;

/// The channel's name, large, over a line saying this is where it begins.
#[derive(IntoElement)]
pub struct ChannelWelcome {
    name: SharedString,
    kind: ChannelKind,
}

impl ChannelWelcome {
    pub fn new(name: SharedString, kind: ChannelKind) -> Self {
        Self { name, kind }
    }
}

impl RenderOnce for ChannelWelcome {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        let t = Tokens::get(cx);
        let title = channel_label(&self.name, self.kind);
        let welcome = if self.kind == ChannelKind::DirectMessage {
            format!(
                "This is the beginning of your conversation with {}.",
                self.name
            )
        } else {
            format!("This is the very beginning of {title}. Say hi!")
        };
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
                    .child(EmojiText::new(title)),
            )
            .child(
                div()
                    .text_size(px(14.))
                    .text_color(t.ink_muted)
                    .child(EmojiText::new(welcome)),
            )
    }
}

pub(super) fn channel_label(name: &str, kind: ChannelKind) -> String {
    let prefix = if kind == ChannelKind::DirectMessage {
        '@'
    } else {
        '#'
    };
    format!("{prefix}{name}")
}
