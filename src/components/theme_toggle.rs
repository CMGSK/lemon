use gpui_kit::assets::IconName;
use gpui_kit::component::{
    ActiveTheme as _, Sizable as _, Theme, ThemeMode,
    button::{Button, ButtonVariants as _},
};
use gpui_kit::*;

/// Lemon starts dark.
pub fn init(cx: &mut App) {
    Theme::change(ThemeMode::Dark, None, cx);
}

/// Switches between the light and dark themes. The icon shows the theme it
/// switches to.
#[derive(IntoElement)]
pub struct ThemeToggle;

impl RenderOnce for ThemeToggle {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        let (icon, tooltip, next) = if cx.theme().is_dark() {
            (IconName::Sun, "Light theme", ThemeMode::Light)
        } else {
            (IconName::Moon, "Dark theme", ThemeMode::Dark)
        };
        Button::new("theme-toggle")
            .ghost()
            .small()
            .icon(icon)
            .tooltip(tooltip)
            .on_click(move |_, window, cx| Theme::change(next, Some(window), cx))
    }
}
