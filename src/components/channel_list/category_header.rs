use gpui_kit::assets::IconName;
use gpui_kit::component::{ActiveTheme as _, Icon, Sizable as _, StyledExt as _};
use gpui_kit::*;

use crate::components::ClickHandler;

/// A foldable category heading above its channels.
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
        div()
            .id(self.id)
            .mt_4()
            .mb_1()
            .px_4()
            .flex()
            .items_center()
            .justify_between()
            .text_xs()
            .font_semibold()
            .text_color(theme.muted_foreground)
            .hover(|this| this.text_color(theme.foreground))
            .cursor_pointer()
            .child(div().truncate().child(self.name))
            .child(Icon::new(chevron).xsmall())
            .on_click(self.on_toggle)
    }
}
