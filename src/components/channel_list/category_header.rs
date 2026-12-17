use gpui_kit::assets::IconName;
use gpui_kit::component::Icon;
use gpui_kit::*;

use crate::components::ClickHandler;
use crate::components::emoji_text::EmojiText;
use crate::design::tokens::Tokens;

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
        let chevron = if self.collapsed {
            IconName::ChevronRight
        } else {
            IconName::ChevronDown
        };
        // Spacing above is padding on a wrapper, not a margin: `list()` measures
        // each row as a layout root, which drops the root's own margin.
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
                .text_size(px(12.))
                .line_height(px(18.))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(t.ink_faint)
                .hover(move |this| this.text_color(ink))
                .cursor_pointer()
                .child(div().truncate().child(EmojiText::new(self.name)))
                .child(Icon::new(chevron).size_3().flex_none())
                .on_click(self.on_toggle),
        )
    }
}
