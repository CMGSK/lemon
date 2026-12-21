use gpui_kit::*;

use super::layout::{field_slot, matches_query};
use super::theme_families::families;
use super::theme_picker::ThemePicker;
use crate::settings::AppSettings;
use lemon_components::card::{Card, SettingRow};
use lemon_components::choice::{Segmented, Switch};
use lemon_components::slider::PercentSlider;
use lemon_theme::tokens::{AvatarShape, Radius};

const THEME: &[&str] = &[
    "appearance",
    "mode",
    "system",
    "auto",
    "theme",
    "themes",
    "dark",
    "light",
    "add",
    "import",
    "custom",
    "open vsx",
    "vscode",
    "json",
    "vsix",
    "community",
    "dracula",
    "catppuccin",
    "nord",
    "tokyo",
];
const GLASS: &[&str] = &[
    "appearance",
    "style",
    "frosted",
    "glass",
    "blur",
    "opaque",
    "transparency",
];
const CORNERS: &[&str] = &[
    "appearance",
    "style",
    "rounded corners",
    "radius",
    "roundness",
    "edges",
    "square",
];
const AVATARS: &[&str] = &[
    "appearance",
    "style",
    "avatar shape",
    "avatars",
    "square",
    "squircle",
    "circle",
    "profile",
    "icon",
];
const ANIMATIONS: &[&str] = &[
    "appearance",
    "animations",
    "motion",
    "reduced",
    "transitions",
    "spring",
];
const SCROLLING: &[&str] = &[
    "appearance",
    "smooth scrolling",
    "wheel",
    "motion",
    "animation",
];

pub(super) fn sections(query: &str, picker: &Entity<ThemePicker>, cx: &App) -> Vec<AnyElement> {
    let families = families(AppSettings::get(cx));
    let themed = matches_query(query, THEME) || families.iter().any(|family| family.matches(query));
    let card = |title: &'static str, rows: Vec<(&[&str], SettingRow)>| {
        let rows: Vec<_> = rows
            .into_iter()
            .filter(|(terms, _)| matches_query(query, terms))
            .map(|(_, row)| row.into_any_element())
            .collect();
        (!rows.is_empty()).then(|| Card::new().title(title).rows(rows).into_any_element())
    };
    let style = vec![
        (GLASS, glass(cx)),
        (CORNERS, corners(cx)),
        (AVATARS, avatars(cx)),
    ];
    let motion = vec![(ANIMATIONS, animations(cx)), (SCROLLING, scrolling(cx))];
    themed
        .then(|| picker.clone().into_any_element())
        .into_iter()
        .chain(card("Style", style))
        .chain(card("Motion", motion))
        .collect()
}

fn glass(cx: &App) -> SettingRow {
    let on = AppSettings::get(cx).glass;
    let switch = Switch::new("settings-glass", "Frosted glass", on)
        .on_toggle(|on, _, cx| AppSettings::update(cx, |s| s.glass = on));
    SettingRow::new("Frosted glass", switch).description("Blurs the desktop behind the window.")
}

fn corners(cx: &App) -> SettingRow {
    let percent = AppSettings::get(cx).corner_radius;
    let set = |percent, cx: &mut App| AppSettings::update(cx, |s| s.corner_radius = percent);
    let slider = PercentSlider::new("settings-corner-radius", "Rounded corners", percent, set)
        .max(Radius::MAX_SCALE);
    SettingRow::new("Rounded corners", field_slot(slider)).reset(
        "settings-corner-radius-reset",
        percent != Radius::DEFAULT_SCALE,
        move |_, cx| set(Radius::DEFAULT_SCALE, cx),
    )
}

fn avatars(cx: &App) -> SettingRow {
    let shapes = [
        (AvatarShape::Square, "Square"),
        (AvatarShape::Squircle, "Squircle"),
        (AvatarShape::Circle, "Circle"),
    ];
    let shape = Segmented::new(
        "settings-avatar-shape",
        shapes,
        AppSettings::get(cx).avatar_shape,
    )
    .on_select(|shape, _, cx| AppSettings::update(cx, |s| s.avatar_shape = shape));
    SettingRow::new("Avatar shape", shape)
}

fn animations(cx: &App) -> SettingRow {
    let on = AppSettings::get(cx).animations;
    let switch = Switch::new("settings-animations", "Animations", on)
        .on_toggle(|on, _, cx| AppSettings::update(cx, |s| s.animations = on));
    SettingRow::new("Animations", switch)
}

fn scrolling(cx: &App) -> SettingRow {
    let settings = AppSettings::get(cx);
    let available = settings.animations;
    let switch = Switch::new(
        "settings-smooth-scroll",
        "Smooth scrolling",
        available && settings.smooth_scroll,
    )
    .disabled(!available)
    .on_toggle(|on, _, cx| AppSettings::update(cx, |s| s.smooth_scroll = on));
    let row = SettingRow::new("Smooth scrolling", switch);
    match available {
        true => row,
        false => row.description("Needs animations."),
    }
}
