use gpui_kit::assets::IconName;
use gpui_kit::component::{
    Sizable as _, ThemeMode,
    button::{Button, ButtonVariants as _},
};
use gpui_kit::*;

use crate::settings::AppSettings;

#[derive(IntoElement)]
pub struct ThemeToggle;

impl RenderOnce for ThemeToggle {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        let (icon, tooltip, next) = if AppSettings::theme(cx).is_dark() {
            (IconName::Sun, "Light theme", ThemeMode::Light)
        } else {
            (IconName::Moon, "Dark theme", ThemeMode::Dark)
        };
        Button::new("theme-toggle")
            .ghost()
            .small()
            .icon(icon)
            .tooltip(tooltip)
            .on_click(move |_, _, cx| AppSettings::set_theme(next, cx))
    }
}
