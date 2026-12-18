//! IBM Plex, bundled so text looks the same on every system. Fluxer draws
//! its UI in Plex too, renamed "Fluxer Sans", "Fluxer Sans SC" and so on.

use std::borrow::Cow;
use std::sync::LazyLock;

use gpui_kit::base::{Root, RootPlugin};
use gpui_kit::component::Theme;

use crate::design::tokens::{Palette, Tokens};
use gpui_kit::{
    App, Context, Div, Empty, FontFallbacks, IntoElement, Render, Stateful, Styled as _, Window,
};

const SANS: &str = "IBM Plex Sans";
const MONO: &str = "IBM Plex Mono";
/// Lemon mode's font, in place of Plex Sans: Homemade Apple, a loopy
/// cursive scrawl. It has one weight and covers Latin-1, accents included.
const SCRAWL: &str = "Homemade Apple";
/// Simplified Chinese.
const SC: &str = "IBM Plex Sans SC";
/// Traditional Chinese.
const TC: &str = "IBM Plex Sans TC";
/// Kana and kanji.
const JP: &str = "IBM Plex Sans JP";
/// Hangul.
const KR: &str = "IBM Plex Sans KR";

/// What Plex Sans lacks comes from these. The CJK faces follow Fluxer's
/// order, `--font-sans` in its `packages/fonts/css/variables.css`.
///
/// Emoji come first. GPUI paints a glyph in colour only when it comes from
/// the color emoji font; without it in the chain, the system fallback picks
/// a font like DejaVu Sans and draws 😳 as a flat outline in the text colour.
/// That is what plain text, such as the composer's placeholder, showed.
const FALLBACKS: [&str; 5] = [crate::emoji::FONT_FAMILY, SC, TC, JP, KR];

/// Small Latin, Mono and Homemade Apple TTFs (~1.2 MB), loaded synchronously before opening the
/// window so first paint uses IBM Plex immediately.
const PRIMARY_FILES: [&[u8]; 7] = [
    include_bytes!("../assets/fonts/IBMPlexSans-Regular.ttf"),
    include_bytes!("../assets/fonts/IBMPlexSans-Italic.ttf"),
    include_bytes!("../assets/fonts/IBMPlexSans-Medium.ttf"),
    include_bytes!("../assets/fonts/IBMPlexSans-SemiBold.ttf"),
    include_bytes!("../assets/fonts/IBMPlexSans-Bold.ttf"),
    include_bytes!("../assets/fonts/IBMPlexMono-Regular.ttf"),
    include_bytes!("../assets/fonts/HomemadeApple-Regular.ttf"),
];

/// Large CJK OTF fallbacks (~64.8 MB), registered asynchronously off the main
/// thread after the window opens.
const CJK_FILES: [&[u8]; 16] = [
    include_bytes!("../assets/fonts/IBMPlexSansJP-Regular.otf"),
    include_bytes!("../assets/fonts/IBMPlexSansJP-Medium.otf"),
    include_bytes!("../assets/fonts/IBMPlexSansJP-SemiBold.otf"),
    include_bytes!("../assets/fonts/IBMPlexSansJP-Bold.otf"),
    include_bytes!("../assets/fonts/IBMPlexSansKR-Regular.otf"),
    include_bytes!("../assets/fonts/IBMPlexSansKR-Medium.otf"),
    include_bytes!("../assets/fonts/IBMPlexSansKR-SemiBold.otf"),
    include_bytes!("../assets/fonts/IBMPlexSansKR-Bold.otf"),
    include_bytes!("../assets/fonts/IBMPlexSansSC-Regular.otf"),
    include_bytes!("../assets/fonts/IBMPlexSansSC-Medium.otf"),
    include_bytes!("../assets/fonts/IBMPlexSansSC-SemiBold.otf"),
    include_bytes!("../assets/fonts/IBMPlexSansSC-Bold.otf"),
    include_bytes!("../assets/fonts/IBMPlexSansTC-Regular.otf"),
    include_bytes!("../assets/fonts/IBMPlexSansTC-Medium.otf"),
    include_bytes!("../assets/fonts/IBMPlexSansTC-SemiBold.otf"),
    include_bytes!("../assets/fonts/IBMPlexSansTC-Bold.otf"),
];

/// The UI font: Plex Sans, or Homemade Apple in Lemon mode.
pub fn sans(lemon: bool) -> &'static str {
    if lemon { SCRAWL } else { SANS }
}

static CACHED_FALLBACKS: LazyLock<FontFallbacks> =
    LazyLock::new(|| FontFallbacks::from_fonts(FALLBACKS.map(Into::into).to_vec()));

/// Call once the theme exists and before opening a window. Loads the small
/// primary Latin/Mono faces synchronously and registers the 65 MB CJK fallback
/// faces asynchronously off the main thread.
pub fn init(cx: &mut App) {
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
    Root::register_plugin(cx, |_, _| Fallbacks);

    let text_system = cx.text_system().clone();
    let task = cx.background_executor().spawn(async move {
        let cjk = CJK_FILES.into_iter().map(Cow::Borrowed).collect();
        text_system.add_fonts(cjk)
    });
    cx.spawn(async move |cx| match task.await {
        Ok(()) => {
            cx.update(|cx| cx.refresh_windows());
        }
        Err(error) => {
            eprintln!("fonts: couldn't load IBM Plex CJK fallbacks: {error}");
        }
    })
    .detach();
}

/// Gives every window's text the color emoji font and the CJK Plex fonts for
/// the characters its own font lacks, before the system's fonts. Dialogs and toasts are inside the
/// root surface too.
struct Fallbacks;

impl Render for Fallbacks {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        Empty
    }
}

impl RootPlugin for Fallbacks {
    fn style(&self, surface: &mut Stateful<Div>, _: &mut Window, _: &mut App) {
        surface.text_style().font_fallbacks = Some(CACHED_FALLBACKS.clone());
    }

    fn has_open_layers(&self, _: &App) -> bool {
        false
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bundled_files_are_the_families_the_ui_names() {
        let mut fonts = fontdb::Database::new();
        for file in PRIMARY_FILES.into_iter().chain(CJK_FILES) {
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
        let cjk = FALLBACKS
            .into_iter()
            .filter(|family| *family != crate::emoji::FONT_FAMILY)
            .flat_map(|family| [400, 500, 600, 700].map(|weight| (family, weight, Normal)));
        let latin = [
            (SANS, 400, Normal),
            (SANS, 400, Italic),
            (SANS, 500, Normal),
            (SANS, 600, Normal),
            (SANS, 700, Normal),
            (MONO, 400, Normal),
            (SCRAWL, 400, Normal),
        ];
        for (family, weight, style) in latin.into_iter().chain(cjk) {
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
        if crate::emoji::EmojiFont::find().is_none() {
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

    #[test]
    fn cjk_comes_from_the_fallbacks() {
        let mut fonts = fontdb::Database::new();
        for file in PRIMARY_FILES.into_iter().chain(CJK_FILES) {
            fonts.load_font_data(file.to_vec());
        }
        let covers = |family: &str, c: char| {
            fonts.faces().any(|face| {
                face.families[0].0 == family
                    && fonts
                        .with_face_data(face.id, |data, index| {
                            swash::FontRef::from_index(data, index as usize)
                                .is_some_and(|font| font.charmap().map(c) != 0)
                        })
                        .unwrap_or(false)
            })
        };
        for (family, text) in [
            (SC, "简体中文们"),
            (TC, "繁體中文們"),
            (JP, "日本語のテキスト"),
            (KR, "한국어 텍스트"),
        ] {
            for c in text.chars().filter(|c| !c.is_whitespace()) {
                assert!(!covers(SANS, c), "{c}");
                assert!(covers(family, c), "{family} {c}");
            }
        }
    }
}
