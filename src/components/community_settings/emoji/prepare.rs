//! Turns an image file into an emoji upload: animations pass through as
//! they are, still images are scaled to fit the emoji square.

use std::io::Cursor;
use std::path::Path;

use image::codecs::{gif::GifDecoder, webp::WebPDecoder};
use image::imageops::FilterType;
use image::{AnimationDecoder as _, ImageFormat};

use fluxer_client::{Error, Result};

/// The side of the square a still emoji is scaled to fit.
const SIDE: u32 = 128;

/// An image the server accepts as an emoji.
pub(super) struct Upload {
    pub mime: &'static str,
    pub bytes: Vec<u8>,
}

fn invalid(message: impl Into<String>) -> Error {
    Error::EmojiImport(message.into())
}

pub(super) async fn file(path: &Path, max_bytes: usize) -> Result<Upload> {
    let bytes = tokio::fs::read(path)
        .await
        .map_err(|error| invalid(format!("Couldn’t read the file: {error}")))?;
    tokio::task::spawn_blocking(move || encode(bytes, max_bytes))
        .await
        .map_err(|error| invalid(error.to_string()))?
}

fn encode(bytes: Vec<u8>, max_bytes: usize) -> Result<Upload> {
    let unsupported = || invalid("Use a PNG, JPEG, GIF or WebP image.");
    let format = image::guess_format(&bytes).map_err(|_| unsupported())?;
    let mime = match format {
        ImageFormat::Png => "image/png",
        ImageFormat::Jpeg => "image/jpeg",
        ImageFormat::Gif => "image/gif",
        ImageFormat::WebP => "image/webp",
        _ => return Err(unsupported()),
    };
    if animated(format, &bytes) {
        return if bytes.len() <= max_bytes {
            Ok(Upload { mime, bytes })
        } else {
            Err(too_large(max_bytes))
        };
    }
    let image = image::load_from_memory_with_format(&bytes, format)
        .map_err(|_| invalid("The image couldn’t be read."))?;
    if image.width() <= SIDE && image.height() <= SIDE && bytes.len() <= max_bytes {
        return Ok(Upload { mime, bytes });
    }
    let mut scaled = Vec::new();
    image
        .resize(SIDE, SIDE, FilterType::Lanczos3)
        .write_to(&mut Cursor::new(&mut scaled), ImageFormat::Png)
        .map_err(|_| invalid("The image couldn’t be resized."))?;
    if scaled.len() > max_bytes {
        return Err(too_large(max_bytes));
    }
    Ok(Upload {
        mime: "image/png",
        bytes: scaled,
    })
}

fn animated(format: ImageFormat, bytes: &[u8]) -> bool {
    match format {
        ImageFormat::Gif => GifDecoder::new(Cursor::new(bytes))
            .is_ok_and(|decoder| decoder.into_frames().take(2).count() > 1),
        ImageFormat::WebP => {
            WebPDecoder::new(Cursor::new(bytes)).is_ok_and(|decoder| decoder.has_animation())
        }
        _ => false,
    }
}

fn too_large(max_bytes: usize) -> Error {
    invalid(format!(
        "Animated emoji must be under {} KB.",
        max_bytes / 1024
    ))
}

/// An emoji name made from a file or emote name: letters, digits and
/// underscores, 2 to 32 of them.
pub(super) fn name_from(raw: &str) -> String {
    let mut name: String = raw
        .chars()
        .map(|c| if c.is_ascii_alphanumeric() { c } else { '_' })
        .take(32)
        .collect();
    while name.len() < 2 {
        name.push('_');
    }
    name
}
