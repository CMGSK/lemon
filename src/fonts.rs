//! IBM Plex, bundled so text looks the same on every system. Fluxer draws
//! its UI in Plex too, renamed "Fluxer Sans", "Fluxer Sans SC" and so on.

use std::borrow::Cow;
use std::sync::LazyLock;

use gpui_kit::base::{Root, RootPlugin};
use gpui_kit::component::Theme;
use gpui_kit::{
    App, Context, Div, Empty, FontFallbacks, IntoElement, Render, Stateful, Styled as _, Window,
};

const SANS: &str = "IBM Plex Sans";
const MONO: &str = "IBM Plex Mono";
/// Simplified Chinese.
const SC: &str = "IBM Plex Sans SC";
/// Traditional Chinese.
const TC: &str = "IBM Plex Sans TC";
/// Kana and kanji.
const JP: &str = "IBM Plex Sans JP";
/// Hangul.
const KR: &str = "IBM Plex Sans KR";

/// What Plex Sans lacks comes from these, in Fluxer's default order:
/// `--font-sans` in its `packages/fonts/css/variables.css`.
const FALLBACKS: [&str; 4] = [SC, TC, JP, KR];

/// Small Latin + Mono TTFs (~1.2 MB), loaded synchronously before opening the
/// window so first paint uses IBM Plex immediately.
const PRIMARY_FILES: [&[u8]; 6] = [
    include_bytes!("../assets/fonts/IBMPlexSans-Regular.ttf"),
    include_bytes!("../assets/fonts/IBMPlexSans-Italic.ttf"),
    include_bytes!("../assets/fonts/IBMPlexSans-Medium.ttf"),
    include_bytes!("../assets/fonts/IBMPlexSans-SemiBold.ttf"),
    include_bytes!("../assets/fonts/IBMPlexSans-Bold.ttf"),
    include_bytes!("../assets/fonts/IBMPlexMono-Regular.ttf"),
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
    Theme::update(cx, |theme| {
        theme.font_family = SANS.into();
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

/// Gives every window's text the CJK Plex fonts for the characters its own
/// font lacks, before the system's fonts. Dialogs and toasts are inside the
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
            .flat_map(|family| [400, 500, 600, 700].map(|weight| (family, weight, Normal)));
        let latin = [
            (SANS, 400, Normal),
            (SANS, 400, Italic),
            (SANS, 500, Normal),
            (SANS, 600, Normal),
            (SANS, 700, Normal),
            (MONO, 400, Normal),
        ];
        for (family, weight, style) in latin.into_iter().chain(cjk) {
            assert_eq!(
                face(family, weight, style),
                Some((family.to_owned(), weight, style)),
                "{family} {weight} {style:?}"
            );
        }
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
