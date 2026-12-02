use gpui_kit::component::{ActiveTheme as _, StyledExt as _, tooltip::Tooltip};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use crate::components::ClickHandler;

const SIZE: f32 = 48.;

/// A guild's icon in the rail. The open guild gets a square tile and a pill
/// on the left edge; hovering others previews both.
#[derive(IntoElement)]
pub struct GuildButton {
    id: ElementId,
    name: SharedString,
    icon: Option<SharedString>,
    selected: bool,
    on_click: Option<ClickHandler>,
}

impl GuildButton {
    pub fn new(id: impl Into<ElementId>, name: SharedString, icon: Option<SharedString>) -> Self {
        Self {
            id: id.into(),
            name,
            icon,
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

impl RenderOnce for GuildButton {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        let theme = cx.theme();
        let group = SharedString::from(format!("guild-button-{}", self.id));
        let (background, foreground) = if self.selected {
            (theme.primary, theme.primary_foreground)
        } else {
            (theme.secondary, theme.secondary_foreground)
        };
        let picture = match self.icon {
            Some(url) => img(url)
                .size_full()
                .object_fit(ObjectFit::Cover)
                .into_any_element(),
            None => div()
                .size_full()
                .flex()
                .items_center()
                .justify_center()
                .text_sm()
                .font_semibold()
                .child(initials(&self.name))
                .into_any_element(),
        };
        let pill =
            div()
                .w_1()
                .rounded_r_md()
                .bg(theme.foreground)
                .map(|pill| match self.selected {
                    true => pill.h_10(),
                    false => pill.h_0().group_hover(group.clone(), |pill| pill.h_5()),
                });
        let tile = div()
            .size(px(SIZE))
            .overflow_hidden()
            .bg(background)
            .text_color(foreground)
            .map(|tile| match self.selected {
                true => tile.rounded_xl(),
                false => tile
                    .rounded_full()
                    .group_hover(group.clone(), |tile| tile.rounded_xl()),
            })
            .child(picture);
        let name = self.name;

        div()
            .id(self.id)
            .group(group)
            .relative()
            .w_full()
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

/// "Rust Lovers Club" becomes "RLC", like a guild icon with no picture.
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
