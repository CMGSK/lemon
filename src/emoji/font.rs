use swash::{CacheKey, FontRef};

/// The font Chromium picks for emoji through fontconfig, which Fluxer shows.
const FAMILY: &str = "Noto Color Emoji";

pub struct EmojiFont {
    data: Vec<u8>,
    offset: u32,
    key: CacheKey,
}

impl EmojiFont {
    /// Scans the system fonts, so call it off the main thread.
    pub fn find() -> Option<Self> {
        let mut fonts = fontdb::Database::new();
        fonts.load_system_fonts();
        let id = fonts.query(&fontdb::Query {
            families: &[fontdb::Family::Name(FAMILY)],
            ..fontdb::Query::default()
        })?;
        let (data, index) = fonts.with_face_data(id, |data, index| (data.to_vec(), index))?;
        let font = FontRef::from_index(&data, index as usize)?;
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
