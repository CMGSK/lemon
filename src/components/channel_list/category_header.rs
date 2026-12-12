use gpui_kit::assets::IconName;
use gpui_kit::component::{ActiveTheme as _, Icon, StyledExt as _};
use gpui_kit::*;

use crate::components::ClickHandler;
use crate::components::emoji_text::EmojiText;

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
        let theme = cx.theme();
        let chevron = if self.collapsed {
            IconName::ChevronRight
        } else {
            IconName::ChevronDown
        };
        // Spacing above is padding on a wrapper, not a margin: `list()` measures
        // each row as a layout root, which drops the root's own margin.
        div().pt_3().child(
            div()
                .id(self.id)
                .mx_2()
                .px_2()
                .py_1p5()
                .gap_1()
                .flex()
                .items_center()
                .justify_between()
                .text_sm()
                .line_height(px(20.))
                .font_semibold()
                .text_color(theme.muted_foreground)
                .hover(|this| this.text_color(theme.foreground))
                .cursor_pointer()
                .child(div().truncate().child(EmojiText::new(self.name)))
                .child(Icon::new(chevron).size_3().flex_none())
                .on_click(self.on_toggle),
        )
    }
}
