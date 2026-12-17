use gpui_kit::component::{ThemeMode, h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use super::layout::{matches_query, row, section, segmented, toggle_switch};
use crate::design::surface::capsule;
use crate::design::tokens::{CONTROL_RADIUS, DarkTheme, LightTheme, Tokens};
use crate::settings::AppSettings;

pub(super) fn sections(query: &str, cx: &App) -> Vec<AnyElement> {
    let settings = AppSettings::get(cx);
    let mut out = Vec::new();

    let mut look_rows = Vec::new();
    if matches_query(query, &["appearance", "mode", "theme", "light", "dark"]) {
        let mode = segmented(
            "settings-theme-mode",
            &[(ThemeMode::Light, "Light"), (ThemeMode::Dark, "Dark")],
            settings.theme,
            cx,
            |mode, _, cx| AppSettings::update(cx, |s| s.theme = mode),
        );
        look_rows.push(
            row(
                "Mode",
                Some("Switch between your light and dark theme."),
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

    if matches_query(
        query,
        &[
            "appearance",
            "rounded",
            "edges",
            "corners",
            "square",
            "window",
        ],
    ) {
        let rounded = toggle_switch(
            "settings-rounded-edges",
            settings.rounded_edges,
            cx,
            |enabled, _, cx| {
                AppSettings::update(cx, |s| s.rounded_edges = enabled);
            },
        );
        look_rows.push(
            row(
                "Rounded edges",
                Some("Round corners across the window, cards, avatars, and controls. Off, edges are square."),
                rounded,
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
            "metrics",
            "fps",
            "frame",
            "frametime",
            "performance",
            "hud",
            "overlay",
            "profiler",
        ],
    ) {
        let metrics = toggle_switch(
            "settings-metrics",
            settings.metrics,
            cx,
            |enabled, _, cx| {
                AppSettings::update(cx, |s| s.metrics = enabled);
            },
        );
        look_rows.push(
            row(
                "Frame metrics",
                Some("Show a floating FPS and frame-time overlay."),
                metrics,
                cx,
            )
            .into_any_element(),
        );
    }

    if !look_rows.is_empty() {
        out.push(section(None, look_rows, cx));
    }

    let mut theme_rows = Vec::new();
    if matches_query(
        query,
        &[
            "appearance",
            "theme",
            "dark",
            "default",
            "gruvbox",
            "hard",
            "medium",
            "soft",
        ],
    ) {
        let active_dark = settings.theme == ThemeMode::Dark;
        let selected = settings.dark_theme;
        theme_rows.push(theme_grid(
            "Dark theme",
            "dark-theme",
            DarkTheme::ALL
                .into_iter()
                .map(|theme| (theme, theme.label(), theme.swatches())),
            selected,
            active_dark,
            cx,
            |theme, _, cx| {
                AppSettings::update(cx, |s| {
                    s.theme = ThemeMode::Dark;
                    s.dark_theme = theme;
                });
            },
        ));
    }

    if matches_query(
        query,
        &[
            "appearance",
            "theme",
            "light",
            "default",
            "gruvbox",
            "hard",
            "medium",
            "soft",
        ],
    ) {
        let active_light = settings.theme == ThemeMode::Light;
        let selected = settings.light_theme;
        theme_rows.push(theme_grid(
            "Light theme",
            "light-theme",
            LightTheme::ALL
                .into_iter()
                .map(|theme| (theme, theme.label(), theme.swatches())),
            selected,
            active_light,
            cx,
            |theme, _, cx| {
                AppSettings::update(cx, |s| {
                    s.theme = ThemeMode::Light;
                    s.light_theme = theme;
                });
            },
        ));
    }

    if !theme_rows.is_empty() {
        out.push(section(Some("Themes"), theme_rows, cx));
    }

    out
}

fn theme_grid<T: Copy + PartialEq + 'static>(
    title: &'static str,
    id_prefix: &'static str,
    themes: impl IntoIterator<Item = (T, &'static str, [Hsla; 3])>,
    selected: T,
    mode_active: bool,
    cx: &App,
    on_pick: impl Fn(T, &mut Window, &mut App) + Clone + 'static,
) -> AnyElement {
    let t = Tokens::get(cx);
    let (ink, muted, hover, accent, edge) = (t.ink, t.ink_muted, t.hover, t.accent, t.edge());
    let (tile_r, preview_r, mini_r) = (t.radius(CONTROL_RADIUS + 1.), t.radius(6.), t.radius(3.));

    v_flex()
        .w_full()
        .px(px(18.))
        .py(px(14.))
        .gap(px(10.))
        .child(
            div()
                .text_size(px(13.5))
                .font_weight(FontWeight::MEDIUM)
                .text_color(ink)
                .child(title),
        )
        .child(
            h_flex()
                .w_full()
                .gap(px(8.))
                .children(themes.into_iter().enumerate().map(
                    move |(index, (theme, label, [window_bg, sheet_bg, accent_color]))| {
                        let chosen = theme == selected;
                        let active = chosen && mode_active;
                        let on_pick = on_pick.clone();
                        let ring = BoxShadow {
                            color: accent.opacity(if active { 0.85 } else { 0.35 }),
                            offset: point(px(0.), px(0.)),
                            blur_radius: px(0.),
                            spread_radius: px(1.5),
                            inset: true,
                        };

                        v_flex()
                            .id((id_prefix, index))
                            .flex_1()
                            .min_w_0()
                            .p(px(10.))
                            .gap(px(8.))
                            .rounded(tile_r)
                            .cursor_pointer()
                            .map(|tile| {
                                if active {
                                    capsule(tile, cx).shadow(vec![ring])
                                } else if chosen {
                                    tile.bg(hover).shadow(vec![ring])
                                } else {
                                    tile.bg(t.well)
                                        .shadow(vec![edge.clone()])
                                        .hover(move |s| s.bg(hover))
                                }
                            })
                            .on_click(move |_, window, cx| on_pick(theme, window, cx))
                            .child(
                                // Mini window + sheet + accent preview card.
                                h_flex()
                                    .w_full()
                                    .h(px(30.))
                                    .p(px(4.))
                                    .gap(px(4.))
                                    .rounded(preview_r)
                                    .bg(window_bg)
                                    .shadow(vec![edge.clone()])
                                    .child(
                                        div()
                                            .w(px(14.))
                                            .h_full()
                                            .rounded(mini_r)
                                            .bg(sheet_bg)
                                            .opacity(0.6),
                                    )
                                    .child(
                                        h_flex()
                                            .flex_1()
                                            .h_full()
                                            .px(px(5.))
                                            .items_center()
                                            .justify_end()
                                            .rounded(mini_r)
                                            .bg(sheet_bg)
                                            .child(
                                                div().size(px(8.)).rounded_full().bg(accent_color),
                                            ),
                                    ),
                            )
                            .child(
                                div()
                                    .truncate()
                                    .text_size(px(12.5))
                                    .when(active, |s| s.font_weight(FontWeight::SEMIBOLD))
                                    .when(!active, |s| s.font_weight(FontWeight::MEDIUM))
                                    .text_color(if active { ink } else { muted })
                                    .child(label),
                            )
                    },
                )),
        )
        .into_any_element()
}
