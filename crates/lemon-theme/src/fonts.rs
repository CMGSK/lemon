use std::borrow::Cow;
use std::sync::{LazyLock, OnceLock};

use gpui_kit::component::Theme;

use crate::tokens::{Palette, Tokens};
use gpui_kit::{App, FontFallbacks, SharedString};

pub const EMOJI: &str = "Noto Color Emoji";
const SANS: &str = "IBM Plex Sans";
const MONO: &str = "IBM Plex Mono";
static CODE: OnceLock<SharedString> = OnceLock::new();
const SCRAWL: &str = "Homemade Apple";

// Emoji first, or GPUI draws them as outlines.
const FALLBACKS: [&str; 1] = [EMOJI];

const PRIMARY_FILES: [&[u8]; 7] = [
    include_bytes!("../fonts/IBMPlexSans-Regular.ttf"),
    include_bytes!("../fonts/IBMPlexSans-Italic.ttf"),
    include_bytes!("../fonts/IBMPlexSans-Medium.ttf"),
    include_bytes!("../fonts/IBMPlexSans-SemiBold.ttf"),
    include_bytes!("../fonts/IBMPlexSans-Bold.ttf"),
    include_bytes!("../fonts/IBMPlexMono-Regular.ttf"),
    include_bytes!("../fonts/HomemadeApple-Regular.ttf"),
];

pub fn sans(lemon: bool) -> &'static str {
    if lemon { SCRAWL } else { SANS }
}

static CACHED_FALLBACKS: LazyLock<FontFallbacks> =
    LazyLock::new(|| FontFallbacks::from_fonts(FALLBACKS.map(Into::into).to_vec()));

pub fn code() -> SharedString {
    CODE.get()
        .cloned()
        .unwrap_or(SharedString::new_static(MONO))
}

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
            if family == SANS {
                assert!(
                    !stands_apart('q', '\u{301}'),
                    "q + U+0301 at weight {weight}"
                );
            }
        }
    }

    #[test]
    fn every_digit_is_as_wide_so_changing_numbers_stay_put() {
        let text_system = gpui_kit::platform::current_platform(true).text_system();
        text_system
            .add_fonts(PRIMARY_FILES.into_iter().map(Cow::Borrowed).collect())
            .unwrap();
        for weight in [400, 500, 600, 700] {
            let mut font = gpui_kit::font(SANS);
            font.weight = gpui_kit::FontWeight(weight as f32);
            let font_id = text_system.font_id(&font).unwrap();
            let width = |digit: char| {
                let run = gpui_kit::FontRun { len: 1, font_id };
                text_system
                    .layout_line(&digit.to_string(), gpui_kit::px(14.), &[run])
                    .width
            };
            assert!(('0'..='9').all(|digit| width(digit) == width('1')));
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
