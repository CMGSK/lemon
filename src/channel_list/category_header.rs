use gpui_kit::*;

use crate::widgets::ClickHandler;
use lemon_components::glyph::Chevron;
use lemon_components::text::EmojiText;
use lemon_theme::tokens::{TextSize, Tokens};

#[derive(IntoElement)]
pub struct CategoryHeader {
    id: ElementId,
    name: SharedString,
    collapsed: bool,
    on_toggle: ClickHandler,
}

impl CategoryHeader {
    pub fn new(
        id: impl Into<ElementId>,
        name: SharedString,
        collapsed: bool,
        on_toggle: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
    ) -> Self {
        Self {
            id: id.into(),
            name,
            collapsed,
            on_toggle: Box::new(on_toggle),
        }
    }
}

impl RenderOnce for CategoryHeader {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        let t = Tokens::get(cx);
        let ink = t.ink_muted;
        let chevron = Chevron::new((self.id.clone(), "chevron"), !self.collapsed, px(12.));
        // `list()` drops a row's outer margin.
        div().pt(px(14.)).child(
            div()
                .id(self.id)
                .mx(px(6.))
                .px(px(10.))
                .py(px(4.))
                .gap_1()
                .flex()
                .items_center()
                .justify_between()
                .text_size(TextSize::Caption)
                .line_height(px(18.))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(t.ink_faint)
                .hover(move |this| this.text_color(ink))
                .cursor_pointer()
                .child(div().truncate().child(EmojiText::new(self.name)))
                .child(chevron)
                .on_click(self.on_toggle),
        )
    }
}
