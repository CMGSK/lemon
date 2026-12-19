//! Imports themes from Open VSX (`.vsix` extensions), VS Code `.json` theme
//! files, flat `.json` theme files, and Lemon's own theme JSON format.

mod open_vsx;
mod parse;
mod vsix;

use std::path::Path;

use anyhow::{Context as _, bail};

use crate::design::tokens::CustomTheme;

pub use open_vsx::{OpenVsxExtension, fetch_vsix_themes, search_open_vsx};
pub use parse::parse_json_themes;

/// Imports one or more themes from a local `.json` or `.vsix` file.
pub fn import_theme_file(path: &Path) -> anyhow::Result<Vec<CustomTheme>> {
    let bytes = std::fs::read(path).with_context(|| format!("Couldn't read {}", path.display()))?;
    let stem = path
        .file_stem()
        .and_then(|s| s.to_str())
        .filter(|s| !s.is_empty());
    let file_name = path
        .file_name()
        .and_then(|s| s.to_str())
        .unwrap_or("Imported file");
    let is_vsix = path
        .extension()
        .and_then(|e| e.to_str())
        .is_some_and(|e| e.eq_ignore_ascii_case("vsix"))
        || bytes.starts_with(b"PK\x03\x04");
    if is_vsix {
        let themes = vsix::extract_themes_from_vsix(&bytes, file_name)?;
        if themes.is_empty() {
            bail!("{file_name} doesn't contain any color themes.");
        }
        return Ok(themes);
    }
    let text =
        String::from_utf8(bytes).with_context(|| format!("{file_name} is not valid UTF-8 text"))?;
    parse::parse_json_themes(&text, stem, Some(file_name))
}
