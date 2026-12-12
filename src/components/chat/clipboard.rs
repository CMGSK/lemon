use std::cell::OnceCell;
use std::path::PathBuf;

use clipboard_rs::{Clipboard, ClipboardContext};
use gpui_kit::ImageFormat;
use reqwest::Url;

// Some GNOME systems use a different format. This is not supported yet. Maybe not ever. Lol.
const URI_LIST: &str = "text/uri-list";

// Give each thread a slot for clipboard to run the clipboard handler.
//
// On X11, each new clipboard context created by the clipboard_rs crate starts a
// background worker that can stay alive after the paste action finishes, because
// they hold its own reference to the context internal state, so dropping caller's
// context doesn't stop them.
// Multiple paste attempts could accumulate workers indefinitely.
//
// Ref. https://docs.rs/crate/clipboard-rs/0.3.6/source/src/platform/x11.rs#396 XD!!!!
thread_local! {
    static CLIPBOARD: OnceCell<Option<ClipboardContext>> = const { OnceCell::new() };
}

/// GPUI's X11 writer only offers text to other apps, so publish the image MIME type directly.
pub(in crate::components) fn write_image(
    format: ImageFormat,
    bytes: Vec<u8>,
) -> anyhow::Result<()> {
    CLIPBOARD.with(|context| {
        let clipboard = context
            .get_or_init(|| ClipboardContext::new().ok())
            .as_ref()
            .ok_or_else(|| anyhow::anyhow!("Couldn't open the system clipboard."))?;
        clipboard
            .set_buffer(format.mime_type(), bytes)
            .map_err(anyhow::Error::from_boxed)
    })
}

/// GPUI reads text and images on Linux, but does not expose file-manager clipboard formats.
/// An empty list means a file offer was detected but should paste nothing.
pub(super) fn copied_paths() -> Option<Vec<PathBuf>> {
    CLIPBOARD.with(|context| {
        let clipboard = context
            .get_or_init(|| ClipboardContext::new().ok())
            .as_ref()?;
        let formats = clipboard.available_formats().ok()?;
        // Only read the standard file-list format. A failed file read
        // must not fall through to plain text
        if !formats.iter().any(|offered| offered == URI_LIST) {
            return None;
        }
        Some(
            clipboard
                .get_buffer(URI_LIST)
                .ok()
                .and_then(|bytes| parse_paths(&bytes))
                .unwrap_or_default(),
        )
    })
}

fn parse_paths(bytes: &[u8]) -> Option<Vec<PathBuf>> {
    let paths: Vec<_> = std::str::from_utf8(bytes)
        .ok()?
        .lines()
        .filter(|line| !line.is_empty() && !line.starts_with('#'))
        .filter_map(|line| Url::parse(line).ok()?.to_file_path().ok())
        .collect();
    (!paths.is_empty()).then_some(paths)
}

#[cfg(test)]
mod tests {
    use std::path::Path;

    use super::*;

    #[test]
    fn reads_local_files_from_uri_lists() {
        let bytes = b"# comment\r\nfile:///tmp/first%20file\r\nhttps://example.com/\r\nfile:///tmp/data.bin\r\n";
        assert_eq!(
            parse_paths(bytes).unwrap(),
            [Path::new("/tmp/first file"), Path::new("/tmp/data.bin")]
        );
        assert!(parse_paths(b"https://example.com/").is_none());
    }
}
