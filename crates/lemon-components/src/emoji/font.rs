use std::path::{Path, PathBuf};
use std::process::Command;

use swash::FontRef;

/// The font Chromium picks for emoji through fontconfig, which Fluxer shows.
pub const FAMILY: &str = lemon_theme::fonts::EMOJI;

pub struct EmojiFont {
    fonts: fontdb::Database,
    face: fontdb::ID,
}

impl EmojiFont {
    /// Locates the color emoji font without scanning every system font when
    /// standard locations or `fc-match` resolve it directly.
    pub fn find() -> Option<Self> {
        if let Some(font) = find_in_known_paths() {
            return Some(font);
        }
        if let Some(font) = find_via_fc_match() {
            return Some(font);
        }
        find_via_fontdb()
    }

    fn from_file(path: &Path, index: usize) -> Option<Self> {
        let mut fonts = fontdb::Database::new();
        fonts.load_font_file(path).ok()?;
        let face = fonts.faces().find(|f| f.index as usize == index)?.id;
        Some(Self { fonts, face })
    }

    /// Fontdb maps the file for the duration of a cache miss. Only the
    /// requested glyph needs to stay resident afterwards.
    pub fn with_font<T>(&self, load: impl FnOnce(FontRef<'_>) -> Option<T>) -> Option<T> {
        self.fonts.with_face_data(self.face, |data, index| {
            load(FontRef::from_index(data, index as usize)?)
        })?
    }
}

fn find_in_known_paths() -> Option<EmojiFont> {
    let mut candidates: Vec<PathBuf> = Vec::with_capacity(6);
    if let Some(data_dir) = dirs::data_local_dir() {
        candidates.push(data_dir.join("fonts/NotoColorEmoji.ttf"));
    }
    for path in [
        "/usr/share/fonts/noto/NotoColorEmoji.ttf",
        "/usr/share/fonts/truetype/noto/NotoColorEmoji.ttf",
        "/usr/share/fonts/google-noto-color-emoji-fonts/Noto-COLRv1.ttf",
        "/usr/share/fonts/google-noto-emoji/NotoColorEmoji.ttf",
        "/run/current-system/sw/share/X11/fonts/NotoColorEmoji.ttf",
    ] {
        candidates.push(PathBuf::from(path));
    }
    for path in candidates {
        if path.is_file()
            && let Some(font) = EmojiFont::from_file(&path, 0)
        {
            return Some(font);
        }
    }
    None
}

fn find_via_fc_match() -> Option<EmojiFont> {
    let output = Command::new("fc-match")
        .args(["-f", "%{family}\n%{file}\n%{index}\n", FAMILY])
        .output()
        .ok()?;
    if !output.status.success() {
        return None;
    }
    let text = std::str::from_utf8(&output.stdout).ok()?;
    let mut lines = text.lines();
    let family = lines.next()?;
    if !family
        .split(',')
        .any(|f| f.trim().eq_ignore_ascii_case(FAMILY))
    {
        return None;
    }
    let path = Path::new(lines.next()?);
    let index = lines.next().and_then(|s| s.parse().ok()).unwrap_or(0);
    EmojiFont::from_file(path, index)
}

fn find_via_fontdb() -> Option<EmojiFont> {
    let mut fonts = fontdb::Database::new();
    fonts.load_system_fonts();
    let id = fonts.query(&fontdb::Query {
        families: &[fontdb::Family::Name(FAMILY)],
        ..fontdb::Query::default()
    })?;
    let (source, index) = fonts.face_source(id)?;
    let fontdb::Source::File(path) = source else {
        return None;
    };
    EmojiFont::from_file(&path, index as usize)
}
