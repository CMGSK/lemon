use gpui_kit::component::{ActiveTheme as _, StyledExt as _};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use super::channel_icon::channel_icon;
use crate::api::ChannelKind;
use crate::components::ClickHandler;
use crate::components::context_menu::channel_menu;
use crate::components::emoji_text::EmojiText;

#[derive(IntoElement)]
pub struct ChannelRow {
    id: ElementId,
    kind: ChannelKind,
    name: EmojiText,
    selected: bool,
    on_click: Option<ClickHandler>,
}

impl ChannelRow {
    pub fn new(id: impl Into<ElementId>, kind: ChannelKind, name: SharedString) -> Self {
        Self {
            id: id.into(),
            kind,
            name: EmojiText::new(name),
            selected: false,
            on_click: None,
        }
    }

    pub fn selected(mut self, selected: bool) -> Self {
        self.selected = selected;
        self
    }

    pub fn on_click(
        mut self,
        handler: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.on_click = Some(Box::new(handler));
        self
    }
}

impl RenderOnce for ChannelRow {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        let theme = cx.theme();
        let (accent, foreground) = (theme.sidebar_accent, theme.foreground);
        let row = div()
            .id(self.id)
            .px_2()
            .h_8()
            .flex()
            .items_center()
            .gap_1p5()
            .rounded_md()
            .text_color(theme.muted_foreground)
            .map(|row| {
                if self.selected {
                    row.bg(accent).text_color(foreground)
                } else {
                    row.hover(|row| row.bg(accent.opacity(0.5)).text_color(foreground))
                }
            })
            .child(channel_icon(self.kind).size_5().flex_none())
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .text_base()
                    .line_height(px(20.))
                    .font_medium()
                    .child(self.name),
            )
            .when_some(self.on_click, |row, handler| {
                row.cursor_pointer().on_click(handler)
            });
        // `list()` lays each row out as a root: a flex root shrinks to its
        // content and drops its own margins, so a block wrapper carries the
        // spacing and stretches the row to the sidebar's width.
        div().pt(px(1.)).px_2().child(channel_menu(row, self.kind))
    }
}
