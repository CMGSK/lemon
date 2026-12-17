use std::path::{Path, PathBuf};
use std::process::Command;

use swash::{CacheKey, FontRef};

/// The font Chromium picks for emoji through fontconfig, which Fluxer shows.
pub const FAMILY: &str = "Noto Color Emoji";

pub struct EmojiFont {
    data: Vec<u8>,
    offset: u32,
    key: CacheKey,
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
        let data = std::fs::read(path).ok()?;
        let font = FontRef::from_index(&data, index)?;
        let (offset, key) = (font.offset, font.key);
        Some(Self { data, offset, key })
    }

    pub fn as_ref(&self) -> FontRef<'_> {
        FontRef {
            data: &self.data,
            offset: self.offset,
            key: self.key,
        }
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
    let (data, index) = fonts.with_face_data(id, |data, index| (data.to_vec(), index))?;
    let font = FontRef::from_index(&data, index as usize)?;
    let (offset, key) = (font.offset, font.key);
    Some(EmojiFont { data, offset, key })
}
