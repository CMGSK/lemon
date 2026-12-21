use gpui_kit::*;

use super::layout::{field_slot, matches_query};
use super::theme_families::families;
use super::theme_picker::ThemePicker;
use crate::settings::{AppSettings, ThemeChoice};
use lemon_components::card::{Card, SettingRow};
use lemon_components::choice::{Segmented, Switch};
use lemon_components::slider::PercentSlider;
use lemon_theme::tokens::{AvatarShape, Radius};

pub(super) fn sections(query: &str, picker: &Entity<ThemePicker>, cx: &mut App) -> Vec<AnyElement> {
    let corners = matches_query(
        query,
        &[
            "appearance",
            "corner",
            "corners",
            "radius",
            "rounded",
            "roundness",
            "edges",
            "square",
            "panels",
            "buttons",
            "cards",
            "embeds",
            "media",
        ],
    )
    .then(|| corner_radius(cx));
    let settings = AppSettings::get(cx);
    let mut out = Vec::new();

    let mut look_rows = Vec::new();
    if matches_query(
        query,
        &[
            "appearance",
            "mode",
            "theme",
            "light",
            "dark",
            "system",
            "auto",
        ],
    ) {
        let mode = Segmented::new(
            "settings-theme-mode",
            [
                (ThemeChoice::System, "System"),
                (ThemeChoice::Light, "Light"),
                (ThemeChoice::Dark, "Dark"),
            ],
            settings.theme,
        )
        .on_select(|mode, _, cx| {
            AppSettings::update(cx, |s| {
                s.theme = mode;
                s.lemon = false;
            })
        });
        look_rows.push(
            SettingRow::new("Mode", mode)
                .description("Follow your desktop, or keep to light or dark.")
                .into_any_element(),
        );
    }

    if matches_query(
        query,
        &[
            "appearance",
            "frosted",
            "glass",
            "blur",
            "opaque",
            "transparency",
        ],
    ) {
        let glass = Switch::new("settings-glass", "Frosted glass", settings.glass).on_toggle(
            |enabled, _, cx| {
                AppSettings::update(cx, |s| s.glass = enabled);
            },
        );
        look_rows.push(
            SettingRow::new("Frosted glass", glass)
                .description("The desktop blurs through the window. Off, surfaces are solid.")
                .into_any_element(),
        );
    }

    if let Some(corners) = corners {
        look_rows.push(corners);
    }

    if matches_query(
        query,
        &[
            "appearance",
            "avatar",
            "avatars",
            "shape",
            "square",
            "squircle",
            "circle",
            "profile",
            "icon",
        ],
    ) {
        let shape = Segmented::new(
            "settings-avatar-shape",
            [
                (AvatarShape::Square, "Square"),
                (AvatarShape::Squircle, "Squircle"),
                (AvatarShape::Circle, "Circle"),
            ],
            settings.avatar_shape,
        )
        .on_select(|shape, _, cx| {
            AppSettings::update(cx, |s| s.avatar_shape = shape);
        });
        look_rows.push(
            SettingRow::new("Avatar shape", shape)
                .description("Choose how user avatars are framed, independent of corner radius.")
                .into_any_element(),
        );
    }

    if matches_query(
        query,
        &[
            "appearance",
            "smooth",
            "scroll",
            "scrolling",
            "wheel",
            "motion",
            "animation",
        ],
    ) {
        let smooth = Switch::new(
            "settings-smooth-scroll",
            "Smooth scrolling",
            settings.smooth_scroll,
        )
        .on_toggle(|enabled, _, cx| {
            AppSettings::update(cx, |s| s.smooth_scroll = enabled);
        });
        look_rows.push(
            SettingRow::new("Smooth scrolling", smooth)
                .description(
                    "Glide smoothly on mouse-wheel ticks. Off, scrolling jumps immediately.",
                )
                .into_any_element(),
        );
    }

    if matches_query(
        query,
        &[
            "appearance",
            "animations",
            "animation",
            "motion",
            "reduce",
            "reduced",
            "transitions",
            "spring",
        ],
    ) {
        let animations = Switch::new("settings-animations", "Animations", settings.animations)
            .on_toggle(|enabled, _, cx| {
                AppSettings::update(cx, |s| s.animations = enabled);
            });
        look_rows.push(
            SettingRow::new("Animations", animations).description("Play UI transitions and spring animations. Off, panels and cards snap immediately.")
            .into_any_element(),
        );
    }

    if !look_rows.is_empty() {
        out.push(Card::new().rows(look_rows).into_any_element());
    }

    let named = matches_query(
        query,
        &[
            "appearance",
            "theme",
            "themes",
            "dark",
            "light",
            "add",
            "import",
            "custom",
            "vsx",
            "open vsx",
            "vscode",
            "json",
            "vsix",
            "community",
            "dracula",
            "catppuccin",
            "nord",
            "tokyo",
        ],
    );
    if named
        || families(settings)
            .iter()
            .any(|family| family.matches(query))
    {
        out.push(picker.clone().into_any_element());
    }

    out
}

fn corner_radius(cx: &App) -> AnyElement {
    let percent = AppSettings::get(cx).corner_radius;
    let set = |percent, cx: &mut App| AppSettings::update(cx, |s| s.corner_radius = percent);
    let slider = PercentSlider::new("settings-corner-radius", "Corner radius", percent, set)
        .max(Radius::MAX_SCALE);
    SettingRow::new("Corner radius", field_slot(slider))
        .description("How round panels, cards, buttons, and chat media are. 0% is square. Switches, sliders, and avatars keep their shape.")
        .reset(
            "settings-corner-radius-reset",
            percent != Radius::DEFAULT_SCALE,
            move |_, cx| set(Radius::DEFAULT_SCALE, cx),
        )
        .into_any_element()
}
