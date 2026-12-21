//! IBM Plex, bundled so text looks the same on every system. Fluxer draws
//! its UI in Plex too, renamed "Fluxer Sans", "Fluxer Sans SC" and so on.

use std::borrow::Cow;
use std::sync::{LazyLock, OnceLock};

use gpui_kit::component::Theme;

use crate::tokens::{Palette, Tokens};
use gpui_kit::{App, FontFallbacks, SharedString};

/// The system colour emoji font, which emoji glyphs are drawn from.
pub const EMOJI: &str = "Noto Color Emoji";
const SANS: &str = "IBM Plex Sans";
const MONO: &str = "IBM Plex Mono";
/// The system's monospace family, for code, once it has been looked up.
static CODE: OnceLock<SharedString> = OnceLock::new();
/// Lemon mode's font, in place of Plex Sans: Homemade Apple, a loopy
/// cursive scrawl. It has one weight and covers Latin-1, accents included.
const SCRAWL: &str = "Homemade Apple";

/// Explicit fallbacks ahead of the OS font stack.
///
/// Emoji come first. GPUI paints a glyph in colour only when it comes from
/// the color emoji font; without it in the chain, the system fallback picks
/// a font like DejaVu Sans and draws 😳 as a flat outline in the text colour.
/// That is what plain text, such as the composer's placeholder, showed.
/// CJK and other scripts fall through to the OS font stack.
const FALLBACKS: [&str; 1] = [EMOJI];

/// Bundled Latin, Mono and Homemade Apple TTFs (~1.2 MB), loaded synchronously
/// before opening the window so first paint uses IBM Plex immediately.
const PRIMARY_FILES: [&[u8]; 7] = [
    include_bytes!("../fonts/IBMPlexSans-Regular.ttf"),
    include_bytes!("../fonts/IBMPlexSans-Italic.ttf"),
    include_bytes!("../fonts/IBMPlexSans-Medium.ttf"),
    include_bytes!("../fonts/IBMPlexSans-SemiBold.ttf"),
    include_bytes!("../fonts/IBMPlexSans-Bold.ttf"),
    include_bytes!("../fonts/IBMPlexMono-Regular.ttf"),
    include_bytes!("../fonts/HomemadeApple-Regular.ttf"),
];

/// The UI font: Plex Sans, or Homemade Apple in Lemon mode.
pub fn sans(lemon: bool) -> &'static str {
    if lemon { SCRAWL } else { SANS }
}

static CACHED_FALLBACKS: LazyLock<FontFallbacks> =
    LazyLock::new(|| FontFallbacks::from_fonts(FALLBACKS.map(Into::into).to_vec()));

/// The font code is drawn in: the system's monospace font, or Plex Mono
/// until it is known or when there is none.
pub fn code() -> SharedString {
    CODE.get()
        .cloned()
        .unwrap_or(SharedString::new_static(MONO))
}

/// Looks up the system's monospace font off the main thread; fontconfig
/// takes about 10 ms to answer.
fn find_code_font() {
    std::thread::spawn(|| {
        if let Some(family) = system_mono() {
            let _ = CODE.set(family.into());
        }
    });
}

#[cfg(target_os = "macos")]
fn system_mono() -> Option<String> {
    Some("Menlo".into())
}

#[cfg(target_os = "windows")]
fn system_mono() -> Option<String> {
    Some("Consolas".into())
}

/// What fontconfig gives for `monospace`: always an installed font.
#[cfg(not(any(target_os = "macos", target_os = "windows")))]
fn system_mono() -> Option<String> {
    let output = std::process::Command::new("fc-match")
        .args(["-f", "%{family[0]}", "monospace"])
        .output()
        .ok()?;
    let family = String::from_utf8(output.stdout).ok()?;
    let family = family.trim();
    (output.status.success() && !family.is_empty()).then(|| family.to_owned())
}

/// Call once the theme exists and before opening a window. Loads the bundled
/// Latin/Mono faces synchronously; other scripts fall back to the OS fonts.
pub fn init(cx: &mut App) {
    find_code_font();
    let primary = PRIMARY_FILES.into_iter().map(Cow::Borrowed).collect();
    if let Err(error) = cx.text_system().add_fonts(primary) {
        eprintln!("fonts: couldn't load IBM Plex, using the system font: {error}");
        return;
    }
    let lemon = cx
        .try_global::<Tokens>()
        .is_some_and(|t| t.look.palette == Palette::Lemon);
    Theme::update(cx, |theme| {
        theme.font_family = sans(lemon).into();
        theme.mono_font_family = MONO.into();
    });
}

/// Apply the explicit emoji fallback only to chat UI. Installing it on
/// the window root loads the entire color font even for a plain login form.
pub fn fallbacks() -> FontFallbacks {
    CACHED_FALLBACKS.clone()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bundled_files_are_the_families_the_ui_names() {
        let mut fonts = fontdb::Database::new();
        for file in PRIMARY_FILES {
            fonts.load_font_data(file.to_vec());
        }
        let face = |family: &'static str, weight: u16, style: fontdb::Style| {
            let query = fontdb::Query {
                families: &[fontdb::Family::Name(family)],
                weight: fontdb::Weight(weight),
                stretch: fontdb::Stretch::Normal,
                style,
            };
            let id = fonts.query(&query)?;
            let face = fonts.face(id)?;
            Some((face.families[0].0.clone(), face.weight.0, face.style))
        };
        use fontdb::Style::{Italic, Normal};
        let latin = [
            (SANS, 400, Normal),
            (SANS, 400, Italic),
            (SANS, 500, Normal),
            (SANS, 600, Normal),
            (SANS, 700, Normal),
            (MONO, 400, Normal),
            (SCRAWL, 400, Normal),
        ];
        for (family, weight, style) in latin {
            assert_eq!(
                face(family, weight, style),
                Some((family.to_owned(), weight, style)),
                "{family} {weight} {style:?}"
            );
        }
    }

    /// Plain text, such as the composer's placeholder, shapes emoji with the
    /// color font so GPUI paints them in colour. Skipped where the system has
    /// no color emoji font.
    #[test]
    fn plain_text_emoji_come_from_the_color_font() {
        let mut system = fontdb::Database::new();
        system.load_system_fonts();
        if !system
            .faces()
            .any(|face| face.families.iter().any(|(family, _)| family == EMOJI))
        {
            return;
        }
        let text_system = gpui_kit::platform::current_platform(true).text_system();
        text_system
            .add_fonts(PRIMARY_FILES.into_iter().map(Cow::Borrowed).collect())
            .unwrap();
        let mut plex = gpui_kit::font(SANS);
        plex.fallbacks = Some(CACHED_FALLBACKS.clone());
        let font_id = text_system.font_id(&plex).unwrap();
        let text = "Message #😳general";
        let layout = text_system.layout_line(
            text,
            gpui_kit::px(14.),
            &[gpui_kit::FontRun {
                len: text.len(),
                font_id,
            }],
        );
        let emoji: Vec<_> = layout
            .runs
            .iter()
            .flat_map(|run| &run.glyphs)
            .filter(|glyph| glyph.is_emoji)
            .map(|glyph| &text[glyph.index..])
            .collect();
        assert_eq!(emoji, ["😳general"]);
    }

    /// Typed accents such as ` and ´ are letters of their own and sit after
    /// the one before them; only combining marks stack on it. Plex Sans ships
    /// its spacing accents in the mark-attachment lookup, which drew a`l` as
    /// "à l̀", so the bundled files are patched to leave them out.
    #[test]
    fn spacing_accents_sit_after_the_letter() {
        let text_system = gpui_kit::platform::current_platform(true).text_system();
        text_system
            .add_fonts(PRIMARY_FILES.into_iter().map(Cow::Borrowed).collect())
            .unwrap();
        let faces = [
            (SANS, 400),
            (SANS, 500),
            (SANS, 600),
            (SANS, 700),
            (SCRAWL, 400),
        ];
        for (family, weight) in faces {
            let mut font = gpui_kit::font(family);
            font.weight = gpui_kit::FontWeight(weight as f32);
            let font_id = text_system.font_id(&font).unwrap();
            let layout = |text: &str| {
                text_system.layout_line(
                    text,
                    gpui_kit::px(14.),
                    &[gpui_kit::FontRun {
                        len: text.len(),
                        font_id,
                    }],
                )
            };
            // Whether the accent is drawn past the middle of the letter.
            let stands_apart = |letter: char, accent: char| {
                let line = layout(&format!("{letter}{accent}"));
                let accent_x = line.runs.iter().flat_map(|run| &run.glyphs).nth(1).unwrap();
                accent_x.position.x > layout(&letter.to_string()).width / 2.
            };
            for (letter, accent) in [('a', '`'), ('l', '`'), ('e', '´'), ('u', '¨')] {
                assert!(
                    stands_apart(letter, accent),
                    "{letter}{accent} in {family} {weight}"
                );
            }
            // Homemade Apple has no combining marks; they come from the fallbacks.
            if family == SANS {
                assert!(
                    !stands_apart('q', '\u{301}'),
                    "q + U+0301 at weight {weight}"
                );
            }
        }
    }

    #[test]
    fn lemon_mode_writes_accents_in_its_own_hand() {
        let mut fonts = fontdb::Database::new();
        for file in PRIMARY_FILES {
            fonts.load_font_data(file.to_vec());
        }
        let face = fonts
            .faces()
            .find(|face| face.families[0].0 == SCRAWL)
            .expect("bundled");
        fonts.with_face_data(face.id, |data, index| {
            let charmap = swash::FontRef::from_index(data, index as usize)
                .unwrap()
                .charmap();
            for c in "áéíóúñÁÉÍÓÚÑüÜç¿¡àèòâêô´¨·—–…€`".chars() {
                assert_ne!(charmap.map(c), 0, "{c}");
            }
        });
    }
}
