//! The palette, radii and elevation. Lemon paints from here, and
//! [`install`](super::install) derives the component library's theme from it,
//! so a mode, theme, or glass change is one swap of this global.

use gpui_kit::{App, BoxShadow, Global, Hsla, Pixels, hsla, point, px, rgb};
use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Mode {
    Dark,
    Light,
}

/// Dark themes Lemon ships with: the neutral default and all three Gruvbox
/// Dark contrast levels (hard, medium, soft).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Deserialize, Serialize)]
pub enum DarkTheme {
    #[default]
    Default,
    GruvboxHard,
    GruvboxMedium,
    GruvboxSoft,
}

impl DarkTheme {
    pub const ALL: [Self; 4] = [
        Self::Default,
        Self::GruvboxHard,
        Self::GruvboxMedium,
        Self::GruvboxSoft,
    ];

    pub const fn label(self) -> &'static str {
        match self {
            Self::Default => "Default",
            Self::GruvboxHard => "Gruvbox Hard",
            Self::GruvboxMedium => "Gruvbox Medium",
            Self::GruvboxSoft => "Gruvbox Soft",
        }
    }

    pub fn swatches(self) -> [Hsla; 3] {
        let t = Tokens::new(Look {
            palette: Palette::Dark(self),
            glass: false,
            rounded_edges: true,
        });
        [t.window, t.sheet, t.accent]
    }
}

/// Light themes Lemon ships with: the neutral default and all three Gruvbox
/// Light contrast levels (hard, medium, soft).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Deserialize, Serialize)]
pub enum LightTheme {
    #[default]
    Default,
    GruvboxHard,
    GruvboxMedium,
    GruvboxSoft,
}

impl LightTheme {
    pub const ALL: [Self; 4] = [
        Self::Default,
        Self::GruvboxHard,
        Self::GruvboxMedium,
        Self::GruvboxSoft,
    ];

    pub const fn label(self) -> &'static str {
        match self {
            Self::Default => "Default",
            Self::GruvboxHard => "Gruvbox Hard",
            Self::GruvboxMedium => "Gruvbox Medium",
            Self::GruvboxSoft => "Gruvbox Soft",
        }
    }

    pub fn swatches(self) -> [Hsla; 3] {
        let t = Tokens::new(Look {
            palette: Palette::Light(self),
            glass: false,
            rounded_edges: true,
        });
        [t.window, t.sheet, t.accent]
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Palette {
    Dark(DarkTheme),
    Light(LightTheme),
}

impl Palette {
    pub const fn mode(self) -> Mode {
        match self {
            Self::Dark(_) => Mode::Dark,
            Self::Light(_) => Mode::Light,
        }
    }
}

/// Paint flags the user picks. `glass` lets the compositor's blur through the
/// window; off, every surface is opaque. `rounded_edges` rounds the window's
/// outer corners; off, edges stay square for compositors that clip them.
#[derive(Clone, Copy, PartialEq, Eq)]
pub struct Look {
    pub palette: Palette,
    pub glass: bool,
    pub rounded_edges: bool,
}

impl Look {
    pub const fn mode(self) -> Mode {
        self.palette.mode()
    }
}

pub struct Tokens {
    pub look: Look,
    /// The window itself: the frost the rail and sidebar sit on.
    pub window: Hsla,
    /// The content sheet and inspector floating inside the window.
    pub sheet: Hsla,
    /// Popovers, the composer, the palette: things above the sheet.
    pub raised: Hsla,
    /// Wells sunk into a surface: code blocks, the search field.
    pub well: Hsla,
    /// The lit capsule behind a selected row or segment.
    pub capsule: Hsla,
    pub ink: Hsla,
    pub ink_muted: Hsla,
    pub ink_faint: Hsla,
    /// Translucent content ink for hover, so fills work on any surface.
    pub hover: Hsla,
    pub hairline: Hsla,
    /// The 1px light catching the top edge of glass.
    pub rim_light: Hsla,
    pub accent: Hsla,
    /// The accent when it colors text: darker in light mode so it reads on white.
    pub accent_text: Hsla,
    pub accent_ink: Hsla,
    /// A faint accent fill: messages and reactions that concern you.
    pub accent_wash: Hsla,
    pub online: Hsla,
    pub idle: Hsla,
    pub danger: Hsla,
    /// Theme-matched hyperlink color for message URLs and bio links.
    pub link: Hsla,
}

pub const WINDOW_RADIUS: f32 = 16.;
pub const SHEET_RADIUS: f32 = 18.;
pub const CARD_RADIUS: f32 = 14.;
pub const CONTROL_RADIUS: f32 = 9.;
pub const GUTTER: f32 = 10.;
/// The user dock and the composer share this height and sit on one line
/// across the window, as they do in other chat apps.
pub const BAR_HEIGHT: f32 = 54.;

impl Global for Tokens {}

impl Tokens {
    pub fn get(cx: &App) -> &Self {
        cx.global::<Self>()
    }

    pub fn new(look: Look) -> Self {
        let a = |alpha: f32| if look.glass { alpha } else { 1. };
        match look.palette {
            Palette::Dark(DarkTheme::Default) => {
                let ink = hsla(225. / 360., 0.30, 0.96, 1.);
                Self {
                    look,
                    window: hsla(235. / 360., 0.30, 0.055, a(0.68)),
                    sheet: hsla(232. / 360., 0.22, 0.10, a(0.62)),
                    raised: hsla(232. / 360., 0.18, 0.15, a(0.985)),
                    well: hsla(235. / 360., 0.35, 0.03, 0.42),
                    capsule: hsla(225. / 360., 0.40, 0.92, 0.10),
                    ink,
                    ink_muted: ink.opacity(0.64),
                    ink_faint: ink.opacity(0.40),
                    hover: ink.opacity(0.055),
                    hairline: ink.opacity(0.07),
                    rim_light: hsla(0., 0., 1., 0.085),
                    accent: hsla(52. / 360., 0.98, 0.62, 1.),
                    accent_text: hsla(52. / 360., 0.98, 0.66, 1.),
                    accent_ink: hsla(45. / 360., 0.70, 0.08, 1.),
                    accent_wash: hsla(52. / 360., 0.98, 0.62, 0.10),
                    online: hsla(150. / 360., 0.70, 0.55, 1.),
                    idle: hsla(36. / 360., 0.95, 0.60, 1.),
                    danger: hsla(354. / 360., 0.85, 0.64, 1.),
                    link: hsla(210. / 360., 0.92, 0.72, 1.),
                }
            }
            Palette::Light(LightTheme::Default) => {
                let ink = hsla(232. / 360., 0.30, 0.12, 1.);
                Self {
                    look,
                    window: hsla(228. / 360., 0.26, 0.91, a(0.70)),
                    sheet: hsla(228. / 360., 0.45, 0.99, a(0.78)),
                    raised: hsla(0., 0., 1., a(0.985)),
                    well: hsla(230. / 360., 0.35, 0.40, 0.06),
                    capsule: hsla(0., 0., 1., 0.92),
                    ink,
                    ink_muted: ink.opacity(0.62),
                    ink_faint: ink.opacity(0.40),
                    hover: ink.opacity(0.045),
                    hairline: ink.opacity(0.08),
                    rim_light: hsla(0., 0., 1., 0.85),
                    accent: hsla(48. / 360., 0.98, 0.52, 1.),
                    accent_text: hsla(38. / 360., 0.95, 0.34, 1.),
                    accent_ink: hsla(40. / 360., 0.70, 0.10, 1.),
                    accent_wash: hsla(48. / 360., 0.98, 0.52, 0.16),
                    online: hsla(150. / 360., 0.62, 0.40, 1.),
                    idle: hsla(34. / 360., 0.95, 0.50, 1.),
                    danger: hsla(354. / 360., 0.75, 0.52, 1.),
                    link: hsla(212. / 360., 0.90, 0.42, 1.),
                }
            }
            Palette::Dark(DarkTheme::GruvboxHard) => gruvbox_dark(
                look,
                hex(0x1d2021, a(0.78)),
                hex(0x282828, a(0.74)),
                hex(0x32302f, a(0.985)),
                hex(0x161819, 0.56),
            ),
            Palette::Dark(DarkTheme::GruvboxMedium) => gruvbox_dark(
                look,
                hex(0x282828, a(0.78)),
                hex(0x32302f, a(0.74)),
                hex(0x3c3836, a(0.985)),
                hex(0x1d2021, 0.48),
            ),
            Palette::Dark(DarkTheme::GruvboxSoft) => gruvbox_dark(
                look,
                hex(0x32302f, a(0.78)),
                hex(0x3c3836, a(0.74)),
                hex(0x46413e, a(0.985)),
                hex(0x282828, 0.46),
            ),
            Palette::Light(LightTheme::GruvboxHard) => gruvbox_light(
                look,
                hex(0xf9f5d7, a(0.80)),
                hex(0xfbf1c7, a(0.84)),
                hex(0xfdf8e4, a(0.985)),
                hex(0xebdbb2, 0.55),
                hex(0xffffff, 0.88),
            ),
            Palette::Light(LightTheme::GruvboxMedium) => gruvbox_light(
                look,
                hex(0xf2e5bc, a(0.80)),
                hex(0xfbf1c7, a(0.84)),
                hex(0xf9f5d7, a(0.985)),
                hex(0xebdbb2, 0.62),
                hex(0xfbf1c7, 0.90),
            ),
            Palette::Light(LightTheme::GruvboxSoft) => gruvbox_light(
                look,
                hex(0xebdbb2, a(0.80)),
                hex(0xf2e5bc, a(0.84)),
                hex(0xfbf1c7, a(0.985)),
                hex(0xd5c4a1, 0.48),
                hex(0xfbf1c7, 0.88),
            ),
        }
    }

    pub fn is_dark(&self) -> bool {
        self.look.mode() == Mode::Dark
    }

    /// Returns `px(radius)` when rounded edges are on, or `px(0.)` when off.
    pub fn radius(&self, radius: f32) -> Pixels {
        if self.look.rounded_edges {
            px(radius)
        } else {
            px(0.)
        }
    }

    pub fn sheet_radius(&self) -> Pixels {
        self.radius(SHEET_RADIUS)
    }

    pub fn card_radius(&self) -> Pixels {
        self.radius(CARD_RADIUS)
    }

    pub fn control_radius(&self) -> Pixels {
        self.radius(CONTROL_RADIUS)
    }

    /// The top-edge highlight every piece of glass gets, so it reads as a
    /// material instead of a flat fill.
    pub fn bevel(&self) -> BoxShadow {
        BoxShadow {
            color: self.rim_light,
            offset: point(px(0.), px(1.)),
            blur_radius: px(0.),
            spread_radius: px(0.),
            inset: true,
        }
    }

    /// A faint inner outline, crisper than a border on translucent glass.
    pub fn edge(&self) -> BoxShadow {
        BoxShadow {
            color: if self.is_dark() {
                hsla(0., 0., 1., 0.05)
            } else {
                self.ink.opacity(0.06)
            },
            offset: point(px(0.), px(0.)),
            blur_radius: px(0.),
            spread_radius: px(1.),
            inset: true,
        }
    }

    /// The sheet's lift off the window frost.
    ///
    /// Blur radii stay compact so GPUI's un-dithered 8-bit shadows don't band
    /// across dark surfaces.
    pub fn sheet_shadow(&self) -> Vec<BoxShadow> {
        let strength = if self.is_dark() { 0.30 } else { 0.09 };
        vec![
            self.bevel(),
            self.edge(),
            shadow(0., 1., 2., 0., strength * 0.6),
            shadow(0., 6., 16., -4., strength),
        ]
    }

    /// Popovers, floating bars, and modals: deeper than the sheet, kept tight
    /// enough to avoid 8-bit gradient banding on dark themes.
    pub fn float_shadow(&self) -> Vec<BoxShadow> {
        let strength = if self.is_dark() { 0.38 } else { 0.14 };
        vec![
            self.bevel(),
            self.edge(),
            shadow(0., 2., 5., 0., strength * 0.5),
            shadow(0., 10., 24., -6., strength),
        ]
    }

    /// Inline cards inside a sheet, such as link embeds: crisp rim light with
    /// a short, subtle lift so they never cast wide dark halos over chat.
    pub fn card_shadow(&self) -> Vec<BoxShadow> {
        let strength = if self.is_dark() { 0.24 } else { 0.08 };
        vec![
            self.bevel(),
            self.edge(),
            shadow(0., 1., 3., 0., strength * 0.6),
            shadow(0., 4., 10., -2., strength),
        ]
    }

    /// Small lit controls: a selected row, a segment, a round button.
    pub fn capsule_shadow(&self) -> Vec<BoxShadow> {
        let strength = if self.is_dark() { 0.30 } else { 0.10 };
        vec![self.bevel(), shadow(0., 1., 3., 0., strength)]
    }

    /// A tinted identity for avatars, server tiles and embeds: a quiet fill
    /// and the ink that sits on it.
    pub fn tint(&self, hue: f32) -> (Hsla, Hsla) {
        let h = hue / 360.;
        if self.is_dark() {
            (hsla(h, 0.42, 0.30, 0.62), hsla(h, 0.85, 0.82, 1.))
        } else {
            (hsla(h, 0.70, 0.86, 0.90), hsla(h, 0.60, 0.32, 1.))
        }
    }
}

fn hex(value: u32, alpha: f32) -> Hsla {
    let mut color: Hsla = rgb(value).into();
    color.a = alpha;
    color
}

fn gruvbox_dark(look: Look, window: Hsla, sheet: Hsla, raised: Hsla, well: Hsla) -> Tokens {
    let ink = hex(0xebdbb2, 1.);
    let accent = hex(0xfabd2f, 1.);
    Tokens {
        look,
        window,
        sheet,
        raised,
        well,
        capsule: hex(0x504945, 0.78),
        ink,
        ink_muted: hex(0xbdae93, 1.),
        ink_faint: hex(0x928374, 1.),
        hover: ink.opacity(0.06),
        hairline: ink.opacity(0.08),
        rim_light: hex(0xfbf1c7, 0.075),
        accent,
        accent_text: accent,
        accent_ink: hex(0x1d2021, 1.),
        accent_wash: accent.opacity(0.12),
        online: hex(0xb8bb26, 1.),
        idle: hex(0xfe8019, 1.),
        danger: hex(0xfb4934, 1.),
        link: hex(0x83a598, 1.),
    }
}

fn gruvbox_light(
    look: Look,
    window: Hsla,
    sheet: Hsla,
    raised: Hsla,
    well: Hsla,
    capsule: Hsla,
) -> Tokens {
    let ink = hex(0x3c3836, 1.);
    let accent = hex(0xd79921, 1.);
    Tokens {
        look,
        window,
        sheet,
        raised,
        well,
        capsule,
        ink,
        ink_muted: hex(0x665c54, 1.),
        ink_faint: hex(0x7c6f64, 1.),
        hover: ink.opacity(0.06),
        hairline: ink.opacity(0.10),
        rim_light: hex(0xfbf1c7, 0.75),
        accent,
        accent_text: hex(0xb57614, 1.),
        accent_ink: hex(0xfbf1c7, 1.),
        accent_wash: accent.opacity(0.16),
        online: hex(0x79740e, 1.),
        idle: hex(0xaf3a03, 1.),
        danger: hex(0x9d0006, 1.),
        link: hex(0x076678, 1.),
    }
}

fn shadow(x: f32, y: f32, blur: f32, spread: f32, alpha: f32) -> BoxShadow {
    BoxShadow {
        color: hsla(232. / 360., 0.45, 0.02, alpha),
        offset: point(px(x), px(y)),
        blur_radius: px(blur),
        spread_radius: px(spread),
        inset: false,
    }
}
