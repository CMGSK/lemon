use gpui_kit::assets::IconName;
use gpui_kit::component::tooltip::Tooltip;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use crate::components::{ClickHandler, HoverHandler};
use crate::design::brand;
use crate::design::tokens::Tokens;

pub const TILE: f32 = 42.;
pub const RADIUS: f32 = 13.;

/// What a rail tile shows.
pub enum Face {
    /// A server: its icon, or its initials on its own tint.
    Guild {
        icon: Option<SharedString>,
        hue: f32,
    },
    /// The lemon, which opens friends and direct messages.
    Home,
}

/// A rail tile as a glass squircle, with a marker pill that springs open
/// while what it opens is open.
#[derive(IntoElement)]
pub struct GuildButton {
    id: ElementId,
    name: SharedString,
    face: Face,
    selected: bool,
    on_click: Option<ClickHandler>,
    on_hover: Option<HoverHandler>,
}

impl GuildButton {
    pub fn new(id: impl Into<ElementId>, name: SharedString, face: Face) -> Self {
        Self {
            id: id.into(),
            name,
            face,
            selected: false,
            on_click: None,
            on_hover: None,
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

    pub fn on_hover(mut self, handler: impl Fn(&bool, &mut Window, &mut App) + 'static) -> Self {
        self.on_hover = Some(Box::new(handler));
        self
    }
}

impl RenderOnce for GuildButton {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        let t = Tokens::get(cx);
        let radius = px(RADIUS);
        let tile = match self.face {
            Face::Home => brand::mark(TILE, RADIUS, IconName::Citrus, cx).into_any_element(),
            Face::Guild { icon, hue } => {
                let picture = match icon {
                    Some(url) => img(url)
                        .id("icon")
                        .size_full()
                        .rounded(radius)
                        .object_fit(ObjectFit::Cover)
                        .into_any_element(),
                    None => {
                        let (fill, ink) = t.tint(hue);
                        div()
                            .size_full()
                            .flex()
                            .items_center()
                            .justify_center()
                            .bg(fill)
                            .text_size(px(14.))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(ink)
                            .child(initials(&self.name))
                            .into_any_element()
                    }
                };
                div()
                    .size_full()
                    .rounded(radius)
                    .overflow_hidden()
                    .child(picture)
                    // Drawn over the picture, so the bevel sits on icons too.
                    .child(
                        div()
                            .absolute()
                            .inset_0()
                            .rounded(radius)
                            .shadow(vec![t.bevel(), t.edge()]),
                    )
                    .into_any_element()
            }
        };
        let marker = if self.selected { 24. } else { 0. };
        let name = self.name;
        div()
            .id(self.id)
            .relative()
            .w_full()
            .flex()
            .justify_center()
            .child(
                div()
                    .absolute()
                    .left_0()
                    .top_0()
                    .bottom_0()
                    .flex()
                    .items_center()
                    .child(
                        div()
                            .w(px(4.))
                            .h(px(marker))
                            .rounded_r(px(4.))
                            .bg(t.ink)
                            .with_spring(
                                "marker",
                                SpringAnimation::new(SpringConfig::new(520., 32., 1.))
                                    .to(px(marker)),
                                |pill, height| pill.h(height),
                            ),
                    ),
            )
            .child(
                div()
                    .id("tile")
                    .relative()
                    .size(px(TILE))
                    .cursor_pointer()
                    .when(!self.selected, |tile| {
                        tile.opacity(0.85).hover(|tile| tile.opacity(1.))
                    })
                    .child(tile)
                    .tooltip(move |window, cx| Tooltip::new(name.clone()).build(window, cx))
                    .when_some(self.on_click, |this, handler| this.on_click(handler))
                    .when_some(self.on_hover, |this, handler| this.on_hover(handler)),
            )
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
