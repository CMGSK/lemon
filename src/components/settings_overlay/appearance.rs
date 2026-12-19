use gpui_kit::*;

use super::layout::{matches_query, row, section};
use super::slider_field::{SliderSpec, slider_field};
use super::theme_families::families;
use super::theme_picker::ThemePicker;
use crate::design::segmented::segmented;
use crate::design::switch::toggle_switch;
use crate::design::tokens::{AvatarShape, Radius};
use crate::settings::{AppSettings, ThemeChoice};

pub(super) fn sections(
    query: &str,
    picker: &Entity<ThemePicker>,
    window: &mut Window,
    cx: &mut App,
) -> Vec<AnyElement> {
    // Built first: the slider needs `cx` mutably, the rows below borrow it.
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
    .then(|| corner_radius(window, cx));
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
        let mode = segmented(
            "settings-theme-mode",
            [
                (ThemeChoice::System, "System"),
                (ThemeChoice::Light, "Light"),
                (ThemeChoice::Dark, "Dark"),
            ],
            settings.theme,
        )
        .build(cx, |mode, _, cx| {
            AppSettings::update(cx, |s| {
                s.theme = mode;
                s.lemon = false;
            })
        });
        look_rows.push(
            row(
                "Mode",
                Some("Follow your desktop, or keep to light or dark."),
                mode,
                cx,
            )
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
        let glass = toggle_switch("settings-glass", settings.glass, cx, |enabled, _, cx| {
            AppSettings::update(cx, |s| s.glass = enabled);
        });
        look_rows.push(
            row(
                "Frosted glass",
                Some("The desktop blurs through the window. Off, surfaces are solid."),
                glass,
                cx,
            )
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
        let shape = segmented(
            "settings-avatar-shape",
            [
                (AvatarShape::Square, "Square"),
                (AvatarShape::Squircle, "Squircle"),
                (AvatarShape::Circle, "Circle"),
            ],
            settings.avatar_shape,
        )
        .build(cx, |shape, _, cx| {
            AppSettings::update(cx, |s| s.avatar_shape = shape);
        });
        look_rows.push(
            row(
                "Avatar shape",
                Some("Choose how user avatars are framed, independent of corner radius."),
                shape,
                cx,
            )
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
        let smooth = toggle_switch(
            "settings-smooth-scroll",
            settings.smooth_scroll,
            cx,
            |enabled, _, cx| {
                AppSettings::update(cx, |s| s.smooth_scroll = enabled);
            },
        );
        look_rows.push(
            row(
                "Smooth scrolling",
                Some("Glide smoothly on mouse-wheel ticks. Off, scrolling jumps immediately."),
                smooth,
                cx,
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
        let animations = toggle_switch(
            "settings-animations",
            settings.animations,
            cx,
            |enabled, _, cx| {
                AppSettings::update(cx, |s| s.animations = enabled);
            },
        );
        look_rows.push(
            row(
                "Animations",
                Some("Play UI transitions and spring animations. Off, panels and cards snap immediately."),
                animations,
                cx,
            )
            .into_any_element(),
        );
    }

    if !look_rows.is_empty() {
        out.push(section(None, look_rows, cx));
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

fn corner_radius(window: &mut Window, cx: &mut App) -> AnyElement {
    let label = "Corner radius";
    let control = slider_field(
        SliderSpec {
            key: "settings-corner-radius",
            label: label.into(),
            max: Radius::MAX_SCALE,
            default: Radius::DEFAULT_SCALE,
        },
        |cx| AppSettings::get(cx).corner_radius,
        |percent, cx| AppSettings::update(cx, |s| s.corner_radius = percent),
        window,
        cx,
    );
    row(
        label,
        Some("How round panels, cards, buttons, and chat media are. 0% is square. Switches, sliders, and avatars keep their shape."),
        control,
        cx,
    )
    .into_any_element()
}
