//! The palette, radii and elevation. Lemon paints from here, and
//! [`install`](super::install) derives the component library's theme from it,
//! so a mode, theme, or glass change is one swap of this global.

use gpui_kit::{App, BoxShadow, Global, Hsla, Pixels, hsla, point, px, rgb};
use serde::{Deserialize, Serialize};

pub mod hue;
mod import;
mod lemon;

pub use import::{extract_themes_from_vsix, import_theme_file, parse_json_themes};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Mode {
    #[default]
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
    pub fn swatches(self) -> [Hsla; 4] {
        let t = Tokens::new(Look {
            palette: Palette::Dark(self),
            glass: false,
            corner_radius: Radius::DEFAULT_SCALE,
            avatar_shape: AvatarShape::default(),
        });
        [t.window, t.sheet, t.ink, t.accent]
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
    pub fn swatches(self) -> [Hsla; 4] {
        let t = Tokens::new(Look {
            palette: Palette::Light(self),
            glass: false,
            corner_radius: Radius::DEFAULT_SCALE,
            avatar_shape: AvatarShape::default(),
        });
        [t.window, t.sheet, t.ink, t.accent]
    }
}

/// RGB colors (each stored as `0xRRGGBB`) for an imported custom theme.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize, Serialize)]
pub struct CustomPalette {
    pub window: u32,
    pub sheet: u32,
    pub raised: u32,
    pub well: u32,
    pub capsule: u32,
    pub ink: u32,
    pub ink_muted: u32,
    pub ink_faint: u32,
    pub accent: u32,
    pub online: u32,
    pub idle: u32,
    pub danger: u32,
    pub link: u32,
}

/// A user-imported theme from Open VSX, a VS Code theme JSON/VSIX, or a
/// Lemon JSON theme.
#[derive(Clone, Debug, PartialEq, Eq, Deserialize, Serialize)]
pub struct CustomTheme {
    pub id: String,
    pub name: String,
    pub appearance: Mode,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source: Option<String>,
    pub palette: CustomPalette,
}

impl CustomTheme {
    pub fn swatches(&self) -> [Hsla; 4] {
        [
            hex(self.palette.window, 1.),
            hex(self.palette.sheet, 1.),
            hex(self.palette.ink, 1.),
            hex(self.palette.accent, 1.),
        ]
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Palette {
    Dark(DarkTheme),
    Light(LightTheme),
    Custom {
        mode: Mode,
        palette: CustomPalette,
    },
    /// The joke theme. See [`lemon`](super::lemon).
    Lemon,
}

impl Palette {
    pub const fn mode(self) -> Mode {
        match self {
            Self::Dark(_) => Mode::Dark,
            Self::Light(_) | Self::Lemon => Mode::Light,
            Self::Custom { mode, .. } => mode,
        }
    }
}

/// How user avatars are masked, independent of `corner_radius`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum AvatarShape {
    Square,
    #[default]
    Squircle,
    Circle,
}

impl AvatarShape {
    pub fn corner_radius(self, size: Pixels) -> Pixels {
        match self {
            Self::Square => px(0.),
            Self::Squircle => size * 0.3,
            Self::Circle => size * 0.5,
        }
    }
}

/// Paint flags the user picks. `glass` lets the compositor's blur through the
/// window; off, every surface is opaque. `corner_radius` scales every box
/// (sheets, cards, popovers, buttons, rows, fields and chat media) in percent
/// of its designed [`Radius`]; 0 is square. Shapes whose outline is the control
/// itself (switches, sliders, pills, dots, play buttons), avatars, guild icons,
/// the brand mark and the window frame keep their shape. `avatar_shape`
/// controls user avatar masking independently of `corner_radius`.
#[derive(Clone, Copy, PartialEq, Eq)]
pub struct Look {
    pub palette: Palette,
    pub glass: bool,
    pub corner_radius: u8,
    pub avatar_shape: AvatarShape,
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

/// The corner every box picks from. Pills, circles, avatars, guild icons, the
/// brand mark and the window frame are shapes rather than boxes and stay out
/// of this scale.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Radius {
    /// The content sheet and inspector.
    Sheet,
    /// Cards, popovers, the composer, embeds, chat media.
    Card,
    /// Buttons, rows, fields, tiles.
    Control,
    /// Tags, tiny icon buttons, thumbnails, miniatures.
    Chip,
}

impl Radius {
    /// `Look::corner_radius` at the designed shape.
    pub const DEFAULT_SCALE: u8 = 100;
    /// The roundest `Look::corner_radius` the settings offer.
    pub const MAX_SCALE: u8 = 150;

    const fn base(self) -> f32 {
        match self {
            Self::Sheet => 18.,
            Self::Card => 14.,
            Self::Control => 9.,
            Self::Chip => 5.,
        }
    }
}
/// The one gap between floating panels, the window edge, and the bars inset
/// in a panel.
pub const GUTTER: f32 = 8.;
/// How wide the channel list starts, and the narrowest and widest it can be
/// dragged, in pixels.
pub const SIDEBAR_WIDTH: u16 = 252;
pub const SIDEBAR_MIN_WIDTH: u16 = 240;
pub const SIDEBAR_MAX_WIDTH: u16 = 440;
/// The server header and the pane header share this height, so their bottom
/// edges run as one line across the window.
pub const HEADER_HEIGHT: f32 = 52.;
/// The user dock and the composer share this height and sit on one line
/// across the window, as they do in other chat apps.
pub const BAR_HEIGHT: f32 = 54.;

// How much of the blurred desktop each layer of glass lets through. Sheets
// and bars stack on the window frost, so each stays thin enough that the
// stack still reads as glass.
const DARK_WINDOW: f32 = 0.60;
const DARK_SHEET: f32 = 0.30;
const LIGHT_WINDOW: f32 = 0.66;
const LIGHT_SHEET: f32 = 0.45;
const BAR: f32 = 0.40;

impl Global for Tokens {}

impl Tokens {
    pub fn get(cx: &App) -> &Self {
        cx.global::<Self>()
    }

    /// Bars that rest on the glass, the composer and the user dock: the
    /// raised color, thinned under glass so the blur still shows through.
    pub fn bar(&self) -> Hsla {
        if self.look.glass {
            self.raised.opacity(BAR)
        } else {
            self.raised
        }
    }

    pub fn new(look: Look) -> Self {
        let a = |alpha: f32| if look.glass { alpha } else { 1. };
        match look.palette {
            Palette::Lemon => lemon::tokens(look),
            Palette::Custom { mode, palette } => custom_tokens(look, mode, palette, a),
            Palette::Dark(DarkTheme::Default) => {
                let ink = hsla(225. / 360., 0.30, 0.96, 1.);
                Self {
                    look,
                    window: hsla(235. / 360., 0.30, 0.055, a(DARK_WINDOW)),
                    sheet: hsla(232. / 360., 0.22, 0.10, a(DARK_SHEET)),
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
                // Lemon paper: warm sand behind cream sheets, so the yellow
                // accent belongs instead of fighting a cold white.
                let ink = hsla(28. / 360., 0.30, 0.13, 1.);
                Self {
                    look,
                    window: hsla(38. / 360., 0.32, 0.85, a(LIGHT_WINDOW)),
                    sheet: hsla(44. / 360., 0.62, 0.962, a(LIGHT_SHEET)),
                    raised: hsla(46. / 360., 0.75, 0.982, a(0.985)),
                    well: hsla(34. / 360., 0.40, 0.32, 0.075),
                    capsule: hsla(48. / 360., 1., 0.975, 0.94),
                    ink,
                    ink_muted: ink.opacity(0.62),
                    ink_faint: ink.opacity(0.40),
                    hover: ink.opacity(0.05),
                    hairline: ink.opacity(0.09),
                    rim_light: hsla(48. / 360., 1., 0.985, 0.8),
                    accent: hsla(48. / 360., 0.98, 0.52, 1.),
                    accent_text: hsla(38. / 360., 0.95, 0.34, 1.),
                    accent_ink: hsla(40. / 360., 0.70, 0.10, 1.),
                    accent_wash: hsla(48. / 360., 0.98, 0.52, 0.22),
                    online: hsla(150. / 360., 0.62, 0.40, 1.),
                    idle: hsla(34. / 360., 0.95, 0.50, 1.),
                    danger: hsla(354. / 360., 0.75, 0.52, 1.),
                    link: hsla(212. / 360., 0.90, 0.42, 1.),
                }
            }
            Palette::Dark(DarkTheme::GruvboxHard) => gruvbox_dark(
                look,
                hex(0x1d2021, a(DARK_WINDOW)),
                hex(0x282828, a(DARK_SHEET)),
                hex(0x32302f, a(0.985)),
                hex(0x161819, 0.56),
            ),
            Palette::Dark(DarkTheme::GruvboxMedium) => gruvbox_dark(
                look,
                hex(0x282828, a(DARK_WINDOW)),
                hex(0x32302f, a(DARK_SHEET)),
                hex(0x3c3836, a(0.985)),
                hex(0x1d2021, 0.48),
            ),
            Palette::Dark(DarkTheme::GruvboxSoft) => gruvbox_dark(
                look,
                hex(0x32302f, a(DARK_WINDOW)),
                hex(0x3c3836, a(DARK_SHEET)),
                hex(0x46413e, a(0.985)),
                hex(0x282828, 0.46),
            ),
            Palette::Light(LightTheme::GruvboxHard) => gruvbox_light(
                look,
                hex(0xf9f5d7, a(LIGHT_WINDOW)),
                hex(0xfbf1c7, a(LIGHT_SHEET)),
                hex(0xfdf8e4, a(0.985)),
                hex(0xebdbb2, 0.55),
                hex(0xffffff, 0.88),
            ),
            Palette::Light(LightTheme::GruvboxMedium) => gruvbox_light(
                look,
                hex(0xf2e5bc, a(LIGHT_WINDOW)),
                hex(0xfbf1c7, a(LIGHT_SHEET)),
                hex(0xf9f5d7, a(0.985)),
                hex(0xebdbb2, 0.62),
                hex(0xfbf1c7, 0.90),
            ),
            Palette::Light(LightTheme::GruvboxSoft) => gruvbox_light(
                look,
                hex(0xebdbb2, a(LIGHT_WINDOW)),
                hex(0xf2e5bc, a(LIGHT_SHEET)),
                hex(0xfbf1c7, a(0.985)),
                hex(0xd5c4a1, 0.48),
                hex(0xfbf1c7, 0.88),
            ),
        }
    }

    pub fn is_dark(&self) -> bool {
        self.look.mode() == Mode::Dark
    }

    pub fn offline(&self) -> Hsla {
        hsla(0., 0., if self.is_dark() { 0.55 } else { 0.45 }, 1.)
    }

    fn is_lemon(&self) -> bool {
        self.look.palette == Palette::Lemon
    }

    /// The one knob every box corner scales by: 0 is square, 1 is the
    /// designed shape.
    fn roundness(&self) -> f32 {
        f32::from(self.look.corner_radius) / f32::from(Radius::DEFAULT_SCALE)
    }

    pub fn radius(&self, role: Radius) -> Pixels {
        px(role.base() * self.roundness())
    }

    /// The corner of a pill `height` tall: fully round at the designed
    /// shape, squarer as the roundness setting goes down.
    pub fn pill(&self, height: Pixels) -> Pixels {
        height / 2. * self.roundness().min(1.)
    }

    /// The corner of a shell that wraps a `role` shape across `pad` of
    /// padding, so the two curves stay concentric.
    pub fn radius_around(&self, role: Radius, pad: f32) -> Pixels {
        px((role.base() + pad) * self.roundness())
    }

    /// The corner of a shape nested `pad` inside a `role` shell, so the two
    /// curves stay concentric.
    pub fn radius_within(&self, role: Radius, pad: f32) -> Pixels {
        px((role.base() - pad).max(0.) * self.roundness())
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
        if self.is_lemon() {
            return lemon::sticker(3.);
        }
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
        if self.is_lemon() {
            return lemon::sticker(5.);
        }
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
        if self.is_lemon() {
            return lemon::sticker(3.);
        }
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
        if self.is_lemon() {
            return lemon::sticker(2.);
        }
        let strength = if self.is_dark() { 0.14 } else { 0.10 };
        vec![self.bevel(), shadow(0., 1., 3., 0., strength)]
    }

    /// A tinted identity for avatars, server tiles and embeds: a quiet fill
    /// and the ink that sits on it.
    pub fn tint(&self, hue: f32) -> (Hsla, Hsla) {
        if self.is_lemon() {
            return lemon::tint(hue);
        }
        let h = hue / 360.;
        if self.is_dark() {
            (hsla(h, 0.42, 0.30, 0.62), hsla(h, 0.85, 0.82, 1.))
        } else {
            (hsla(h, 0.70, 0.86, 0.90), hsla(h, 0.60, 0.32, 1.))
        }
    }
}

pub(super) fn hex(value: u32, alpha: f32) -> Hsla {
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
        capsule: ink.opacity(0.10),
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

fn custom_tokens(look: Look, mode: Mode, p: CustomPalette, a: impl Fn(f32) -> f32) -> Tokens {
    let ink = hex(p.ink, 1.);
    let accent = hex(p.accent, 1.);
    let accent_ink = if relative_luminance(p.accent) > 0.36 {
        hex(0x14161a, 1.)
    } else {
        hex(0xf8f9fb, 1.)
    };
    let accent_text_rgb = readable_accent_text(p.accent, p.sheet, mode);
    let accent_text = hex(accent_text_rgb, 1.);
    match mode {
        Mode::Dark => Tokens {
            look,
            window: hex(p.window, a(DARK_WINDOW)),
            sheet: hex(p.sheet, a(DARK_SHEET)),
            raised: hex(p.raised, a(0.985)),
            well: hex(p.well, 0.52),
            capsule: hex(p.capsule, 0.50),
            ink,
            ink_muted: hex(p.ink_muted, 1.),
            ink_faint: hex(p.ink_faint, 1.),
            hover: ink.opacity(0.06),
            hairline: ink.opacity(0.08),
            rim_light: hsla(0., 0., 1., 0.08),
            accent,
            accent_text,
            accent_ink,
            accent_wash: accent.opacity(0.12),
            online: hex(p.online, 1.),
            idle: hex(p.idle, 1.),
            danger: hex(p.danger, 1.),
            link: hex(p.link, 1.),
        },
        Mode::Light => Tokens {
            look,
            window: hex(p.window, a(LIGHT_WINDOW)),
            sheet: hex(p.sheet, a(LIGHT_SHEET)),
            raised: hex(p.raised, a(0.985)),
            well: hex(p.well, 0.55),
            capsule: hex(p.capsule, 0.90),
            ink,
            ink_muted: hex(p.ink_muted, 1.),
            ink_faint: hex(p.ink_faint, 1.),
            hover: ink.opacity(0.055),
            hairline: ink.opacity(0.09),
            rim_light: hsla(0., 0., 1., 0.80),
            accent,
            accent_text,
            accent_ink,
            accent_wash: accent.opacity(0.16),
            online: hex(p.online, 1.),
            idle: hex(p.idle, 1.),
            danger: hex(p.danger, 1.),
            link: hex(p.link, 1.),
        },
    }
}

pub(crate) fn relative_luminance(rgb24: u32) -> f32 {
    let channel = |c: u32| {
        let s = (c & 0xff) as f32 / 255.0;
        if s <= 0.04045 {
            s / 12.92
        } else {
            ((s + 0.055) / 1.055).powf(2.4)
        }
    };
    0.2126 * channel(rgb24 >> 16) + 0.7152 * channel(rgb24 >> 8) + 0.0722 * channel(rgb24)
}

pub(crate) fn contrast_ratio(a: u32, b: u32) -> f32 {
    let la = relative_luminance(a);
    let lb = relative_luminance(b);
    let (hi, lo) = if la > lb { (la, lb) } else { (lb, la) };
    (hi + 0.05) / (lo + 0.05)
}

pub(crate) fn blend_rgb(base: u32, target: u32, t: f32) -> u32 {
    let t = t.clamp(0.0, 1.0);
    let mix = |shift: u32| {
        let a = ((base >> shift) & 0xff) as f32;
        let b = ((target >> shift) & 0xff) as f32;
        (a + (b - a) * t).round().clamp(0.0, 255.0) as u32
    };
    (mix(16) << 16) | (mix(8) << 8) | mix(0)
}

fn readable_accent_text(accent: u32, sheet: u32, mode: Mode) -> u32 {
    if contrast_ratio(accent, sheet) >= 3.8 {
        return accent;
    }
    let toward = match mode {
        Mode::Dark => 0xffffff,
        Mode::Light => 0x101216,
    };
    for step in 1..=8 {
        let candidate = blend_rgb(accent, toward, step as f32 * 0.1);
        if contrast_ratio(candidate, sheet) >= 4.2 {
            return candidate;
        }
    }
    blend_rgb(accent, toward, 0.5)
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

#[cfg(test)]
mod tests {
    use super::*;

    fn tokens(corner_radius: u8) -> Tokens {
        Tokens::new(Look {
            palette: Palette::Dark(DarkTheme::default()),
            glass: false,
            corner_radius,
            avatar_shape: AvatarShape::default(),
        })
    }

    #[test]
    fn corner_radius_scales_every_role_from_square_to_rounder() {
        assert_eq!(tokens(0).radius(Radius::Card), px(0.));
        assert_eq!(tokens(0).radius_around(Radius::Control, 3.), px(0.));
        assert_eq!(tokens(100).radius(Radius::Control), px(9.));
        assert_eq!(tokens(150).radius(Radius::Sheet), px(27.));
    }

    #[test]
    fn nested_corners_stay_concentric_at_any_scale() {
        for scale in [50, 100, 150] {
            let t = tokens(scale);
            let k = f32::from(scale) / 100.;
            assert_eq!(t.radius_around(Radius::Control, 3.), px((9. + 3.) * k));
            assert_eq!(t.radius_within(Radius::Chip, 3.), px((5. - 3.) * k));
        }
    }
}
