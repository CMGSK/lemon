use gpui_kit::assets::IconName;
use gpui_kit::component::{ActiveTheme as _, Icon, StyledExt as _, tooltip::Tooltip};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use crate::components::ClickHandler;

const SIZE: f32 = 48.;

#[derive(IntoElement)]
pub struct GuildButton {
    id: ElementId,
    name: SharedString,
    icon: Option<SharedString>,
    symbol: Option<IconName>,
    selected: bool,
    on_click: Option<ClickHandler>,
}

impl GuildButton {
    pub fn new(id: impl Into<ElementId>, name: SharedString, icon: Option<SharedString>) -> Self {
        Self {
            id: id.into(),
            name,
            icon,
            symbol: None,
            selected: false,
            on_click: None,
        }
    }

    pub fn symbol(mut self, symbol: IconName) -> Self {
        self.symbol = Some(symbol);
        self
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

impl RenderOnce for GuildButton {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        let theme = cx.theme();
        let group = SharedString::from(format!("guild-button-{}", self.id));
        let (background, foreground) = if self.selected {
            (theme.primary, theme.primary_foreground)
        } else {
            (theme.secondary, theme.secondary_foreground)
        };
        let picture = match (self.icon, self.symbol) {
            (_, Some(symbol)) => Icon::new(symbol).size(px(24.)).into_any_element(),
            (Some(url), None) => img(url)
                .size_full()
                .object_fit(ObjectFit::Cover)
                .into_any_element(),
            (None, None) => div()
                .size_full()
                .flex()
                .items_center()
                .justify_center()
                .text_sm()
                .font_semibold()
                .child(initials(&self.name))
                .into_any_element(),
        };
        let pill = div().w_1().rounded_r_md().bg(theme.foreground).map(|pill| {
            if self.selected {
                pill.h_10()
            } else {
                pill.h_0().group_hover(group.clone(), |pill| pill.h_5())
            }
        });
        let tile = div()
            .size(px(SIZE))
            .flex()
            .items_center()
            .justify_center()
            .overflow_hidden()
            .bg(background)
            .text_color(foreground)
            .map(|tile| {
                if self.selected {
                    tile.rounded_xl()
                } else {
                    tile.rounded_full()
                        .group_hover(group.clone(), |tile| tile.rounded_xl())
                }
            })
            .child(picture);
        let name = self.name;

        div()
            .id(self.id)
            .group(group)
            .relative()
            .w_full()
            .flex_none()
            .flex()
            .justify_center()
            .cursor_pointer()
            .child(
                div()
                    .absolute()
                    .left_0()
                    .top_0()
                    .bottom_0()
                    .flex()
                    .items_center()
                    .child(pill),
            )
            .child(tile)
            .tooltip(move |window, cx| Tooltip::new(name.clone()).build(window, cx))
            .when_some(self.on_click, |this, handler| this.on_click(handler))
    }
}

fn initials(name: &str) -> SharedString {
    name.split_whitespace()
        .filter_map(|word| word.chars().next())
        .take(3)
        .collect::<String>()
        .into()
}

#[cfg(test)]
mod tests {
    use super::initials;

    #[test]
    fn initials_take_the_first_letter_of_up_to_three_words() {
        assert_eq!(initials("calvos"), "c");
        assert_eq!(initials("Rust Lovers Club Madrid"), "RLC");
        assert_eq!(initials("  "), "");
    }
}
