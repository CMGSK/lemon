use std::sync::Arc;

use swash::{CacheKey, FontRef};

/// The font Chromium picks for emoji through fontconfig, which Fluxer shows.
const FAMILY: &str = "Noto Color Emoji";

pub struct EmojiFont {
    /// The file mapped, so only the glyphs drawn take memory.
    data: Arc<dyn AsRef<[u8]> + Send + Sync>,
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
        // SAFETY: a font file another process rewrites while it is mapped can
        // crash the app, a risk every font stack that maps fonts takes.
        let (data, index) = unsafe { fonts.make_shared_face_data(id) }?;
        let font = FontRef::from_index((*data).as_ref(), index as usize)?;
        let (offset, key) = (font.offset, font.key);
        Some(Self { data, offset, key })
    }

    pub fn as_ref(&self) -> FontRef<'_> {
        FontRef {
            data: (*self.data).as_ref(),
            offset: self.offset,
            key: self.key,
        }
    }
}
