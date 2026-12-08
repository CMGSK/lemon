use gpui_kit::assets::IconName;
use gpui_kit::component::{
    ActiveTheme as _, Icon, Sizable as _, ThemeMode,
    button::{Button, ButtonVariants as _},
    h_flex,
    setting::{SettingField, SettingGroup, SettingItem, SettingPage},
};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use crate::settings::{AppSettings, Settings};

const TITLE: &str = "Appearance";

pub(super) fn page() -> SettingPage {
    let theme = SettingField::render(|_, window, cx| theme_swatches(window, cx)).on_reset(
        |cx| AppSettings::get(cx).theme != Settings::default().theme,
        |_, cx| AppSettings::update(cx, |settings| settings.theme = Settings::default().theme),
    );
    SettingPage::new(TITLE).group(
        SettingGroup::new()
            .item(SettingItem::new("Theme", theme).keywords([TITLE, "Light", "Dark"])),
    )
}

fn theme_swatches(window: &mut Window, cx: &mut App) -> Div {
    let [light_focus, dark_focus] = window
        .use_keyed_state("settings-theme-focus", cx, |_, cx| {
            [cx.focus_handle(), cx.focus_handle()]
        })
        .read(cx)
        .clone();
    h_flex()
        .gap_3()
        .child(theme_swatch(ThemeMode::Light, &light_focus, window, cx))
        .child(theme_swatch(ThemeMode::Dark, &dark_focus, window, cx))
}

fn theme_swatch(mode: ThemeMode, focus: &FocusHandle, window: &Window, cx: &App) -> Button {
    let (id, label, color, check_color) = match mode {
        ThemeMode::Light => ("light-theme-swatch", "Light theme", white(), black()),
        ThemeMode::Dark => ("dark-theme-swatch", "Dark theme", black(), white()),
    };
    let theme = cx.theme();
    let selected = AppSettings::get(cx).theme == mode;
    let border = if focus.is_focused(window) {
        theme.ring
    } else {
        theme.muted_foreground
    };

    Button::new(id)
        .text()
        .tooltip(label)
        .accessibility_label(label)
        .toggled(selected)
        .track_focus(focus)
        .child(
            div()
                .size(px(36.))
                .rounded_full()
                .border_2()
                .border_color(border)
                .bg(color)
                .flex()
                .items_center()
                .justify_center()
                .when(selected, |swatch| {
                    swatch.child(Icon::new(IconName::Check).small().text_color(check_color))
                }),
        )
        .on_click(move |_, _, cx| AppSettings::update(cx, |settings| settings.theme = mode))
}
