use std::cell::OnceCell;
use std::path::PathBuf;

use clipboard_rs::{Clipboard, ClipboardContext};
use gpui_kit::ImageFormat;

use crate::files::local_path;

const URI_LIST: &str = "text/uri-list";

// Reused: on X11 every new context leaks a worker thread.
thread_local! {
    static CLIPBOARD: OnceCell<Option<ClipboardContext>> = const { OnceCell::new() };
}

// Tests must not depend on what the desktop has copied.
fn open() -> Option<ClipboardContext> {
    (!cfg!(test)).then(ClipboardContext::new)?.ok()
}

// GPUI's X11 writer only offers text.
pub(crate) fn write_image(format: ImageFormat, bytes: Vec<u8>) -> anyhow::Result<()> {
    CLIPBOARD.with(|context| {
        let clipboard = context
            .get_or_init(open)
            .as_ref()
            .ok_or_else(|| anyhow::anyhow!("Couldn't open the system clipboard."))?;
        clipboard
            .set_buffer(format.mime_type(), bytes)
            .map_err(anyhow::Error::from_boxed)
    })
}

// An empty list means files were offered but none can be pasted.
pub(super) fn copied_paths() -> Option<Vec<PathBuf>> {
    CLIPBOARD.with(|context| {
        let clipboard = context.get_or_init(open).as_ref()?;
        let formats = clipboard.available_formats().ok()?;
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
        .filter_map(local_path)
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
