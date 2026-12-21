//! Lemon's look: frosted glass over themed surfaces, floating sheets, and
//! the controls drawn on them. `docs/design.md` explains the decisions.

pub mod brand;
pub mod button;
pub mod fonts;
pub mod glide;
pub mod hue;
mod lemon;
pub mod motion;
pub mod segmented;
pub mod surface;
pub mod switch;
pub mod theme_import;
pub mod tokens;
pub mod waveform;
pub mod window_chrome;
pub mod zoom;

use std::time::Duration;

use gpui_kit::base::{ScrollbarEntrance, ScrollbarMode, ScrollbarMotion};
use gpui_kit::component::{Theme, ThemeMode};
use gpui_kit::{App, Hsla, WindowBackgroundAppearance, px};

use tokens::{Look, Mode, Palette, Radius, Tokens, WINDOW_RADIUS};

/// How long scrollbars stay visible after scrolling stops before fading out.
const SCROLLBAR_IDLE: Duration = Duration::from_millis(900);
const SCROLLBAR_ENTER: Duration = Duration::from_millis(120);
const SCROLLBAR_EXIT: Duration = Duration::from_millis(250);
const SCROLLBAR_EXPAND: Duration = Duration::from_millis(180);

/// Makes `look` current: the tokens global, the component library's theme
/// colors that match it, and every window's compositor backdrop.
pub fn install(look: Look, cx: &mut App) {
    let tokens = Tokens::new(look);
    Theme::change(
        match look.mode() {
            Mode::Dark => ThemeMode::Dark,
            Mode::Light => ThemeMode::Light,
        },
        None,
        cx,
    );
    Theme::update(cx, |theme| {
        theme.font_family = crate::fonts::sans(look.palette == Palette::Lemon).into();
        theme.focus_ring = false;
        theme.shadow = false;
        // The library squares its pills (slider track and thumb) whenever this
        // is zero, so square mode keeps it a hair above zero: boxes still read
        // square and pills stay round.
        theme.radius = tokens.radius(Radius::Control).max(px(0.01));
        theme.radius_lg = tokens.radius(Radius::Card);
        theme.window_radius = px(WINDOW_RADIUS);
        theme.scrollbar_mode = ScrollbarMode::Scrolling;
        let opaque = |color: Hsla| Hsla { a: 1., ..color };
        let colors = &mut theme.colors;
        // Library surfaces such as dialogs and the settings page paint this, so
        // it stays opaque; the window frost is `Tokens::window`.
        colors.background = opaque(tokens.raised);
        colors.foreground = tokens.ink;
        colors.muted = tokens.hover;
        colors.muted_foreground = tokens.ink_muted;
        colors.border = tokens.hairline;
        colors.input = tokens.hairline;
        colors.popover = tokens.raised;
        colors.popover_foreground = tokens.ink;
        colors.title_bar = tokens.window;
        colors.title_bar_border = tokens.hairline;
        colors.window_border = tokens.hairline;
        colors.sidebar = tokens.sheet;
        colors.sidebar_accent = tokens.capsule;
        colors.sidebar_border = tokens.hairline;
        colors.accent = tokens.hover;
        colors.accent_foreground = tokens.ink;
        colors.list_hover = tokens.hover;
        colors.primary = tokens.accent;
        colors.primary_hover = tokens.accent.opacity(0.9);
        colors.primary_active = tokens.accent.opacity(0.8);
        colors.primary_foreground = tokens.accent_ink;
        colors.secondary = tokens.hover;
        colors.secondary_hover = tokens.ink.opacity(0.1);
        colors.secondary_active = tokens.ink.opacity(0.1);
        colors.success = tokens.online;
        colors.warning = tokens.idle;
        colors.danger = tokens.danger;
        colors.caret = tokens.accent;
        colors.selection = tokens.accent.opacity(0.32);
        colors.ring = tokens.accent;
        colors.slider_bar = tokens.accent;
        colors.slider_thumb = gpui_kit::white();
        colors.switch = tokens.ink.opacity(0.18);
        colors.switch_thumb = gpui_kit::white();
        colors.scrollbar = gpui_kit::transparent_black();
        colors.scrollbar_thumb = tokens.ink.opacity(0.16);
        colors.scrollbar_thumb_hover = tokens.ink.opacity(0.28);
    });
    let base = gpui_kit::base::Theme::global_mut(cx);
    base.scrollbar = base.scrollbar.clone().with_motion(
        ScrollbarMotion::default()
            .with_idle(SCROLLBAR_IDLE)
            .with_enter(SCROLLBAR_ENTER)
            .with_exit(SCROLLBAR_EXIT)
            .with_expand(SCROLLBAR_EXPAND)
            .with_entrance(ScrollbarEntrance::Fade),
    );
    cx.set_global(tokens);
    let appearance = backdrop(look);
    for window in cx.windows() {
        window
            .update(cx, |_, window, _| {
                window.set_background_appearance(appearance);
                window.refresh();
            })
            .ok();
    }
}

/// What the compositor draws behind the window: the blurred desktop under
/// glass, nothing otherwise.
pub fn backdrop(look: Look) -> WindowBackgroundAppearance {
    if look.glass {
        WindowBackgroundAppearance::Blurred
    } else {
        WindowBackgroundAppearance::Opaque
    }
}
