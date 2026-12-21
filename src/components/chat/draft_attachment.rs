use std::fs::File;
use std::io::{BufRead, BufReader, Cursor, Seek};
use std::path::Path;
use std::sync::Arc;

use anyhow::Context as _;
use gpui_kit::component::h_flex;
use gpui_kit::*;

use fluxer_client::AttachmentUpload;

const BYTES_PER_MB: u64 = 1024 * 1024;
const THUMBNAIL_SIZE: u32 = 144;

/// A file staged in the composer, with a thumbnail when it is an image.
pub(super) struct DraftAttachment {
    pub id: usize,
    pub upload: AttachmentUpload,
    pub thumbnail: Option<Arc<RenderImage>>,
    pub error: Option<SharedString>,
}

impl DraftAttachment {
    pub fn load(id: usize, path: &Path, max_file_size: u64) -> anyhow::Result<Self> {
        let filename = path
            .file_name()
            .context("The selected file has no filename")?
            .to_string_lossy()
            .into_owned();
        // Check before opening so a copied named pipe cannot block staging.
        let metadata =
            std::fs::metadata(path).with_context(|| format!("Couldn't open {filename}"))?;
        anyhow::ensure!(metadata.is_file(), "{filename} is not a regular file");
        let file = File::open(path).with_context(|| format!("Couldn't open {filename}"))?;
        let metadata = file
            .metadata()
            .with_context(|| format!("Couldn't check the size of {filename}"))?;
        anyhow::ensure!(metadata.is_file(), "{filename} is not a regular file");
        Self::check_size(&filename, metadata.len(), max_file_size)?;

        let reader = image::ImageReader::new(BufReader::new(file))
            .with_guessed_format()
            .with_context(|| format!("Couldn't read {filename}"))?;
        let format = reader.format();
        let thumbnail = format.and_then(|_| Self::image_thumbnail(reader));
        let content_type = format
            .map(|format| format.to_mime_type())
            .or_else(|| mime_guess::from_path(path).first_raw())
            .unwrap_or("application/octet-stream");
        Ok(Self {
            id,
            upload: AttachmentUpload::new(filename, content_type, path.to_path_buf(), &metadata),
            thumbnail,
            error: None,
        })
    }

    pub fn from_image(id: usize, image: Image, max_file_size: u64) -> anyhow::Result<Self> {
        let filename = format!("clipboard.{}", image.format.extension());
        Self::check_size(&filename, image.bytes.len() as u64, max_file_size)?;
        let thumbnail = image::ImageReader::new(Cursor::new(&image.bytes))
            .with_guessed_format()
            .ok()
            .and_then(Self::image_thumbnail);
        Ok(Self {
            id,
            upload: AttachmentUpload::from_bytes(filename, image.format.mime_type(), image.bytes),
            thumbnail,
            error: None,
        })
    }

    fn check_size(filename: &str, size: u64, max_file_size: u64) -> anyhow::Result<()> {
        if size > max_file_size {
            let limit = if max_file_size.is_multiple_of(BYTES_PER_MB) {
                format!("{} Mb", max_file_size / BYTES_PER_MB)
            } else {
                format!("{max_file_size} bytes")
            };
            anyhow::bail!("{filename} exceeds the {limit} per-file limit.");
        }
        Ok(())
    }

    fn image_thumbnail(
        reader: image::ImageReader<impl BufRead + Seek>,
    ) -> Option<Arc<RenderImage>> {
        let mut pixels = reader
            .decode()
            .ok()?
            .thumbnail(THUMBNAIL_SIZE, THUMBNAIL_SIZE)
            .into_rgba8();
        // GPUI render images use BGRA.
        for pixel in pixels.pixels_mut() {
            pixel.0.swap(0, 2);
        }
        Some(Arc::new(RenderImage::new([image::Frame::new(pixels)])))
    }

    pub fn preview(&self) -> AnyElement {
        if let Some(thumbnail) = &self.thumbnail {
            return img(thumbnail.clone())
                .size_full()
                .object_fit(ObjectFit::Contain)
                .into_any_element();
        }
        let extension = Path::new(&self.upload.filename).extension();
        let label = match extension.filter(|extension| !extension.is_empty()) {
            Some(extension) => format!(".{}", extension.to_string_lossy()),
            None => "File".into(),
        };
        h_flex()
            .size_full()
            .justify_center()
            .px_2()
            .child(div().truncate().child(label))
            .into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use super::DraftAttachment;

    #[test]
    fn rejects_an_attachment_over_the_per_file_limit() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("video.mp4");
        let file = std::fs::File::create(&path).unwrap();
        let limit = 8 * 1024 * 1024;
        file.set_len(limit + 1).unwrap();

        let error = DraftAttachment::load(0, &path, limit).err().unwrap();
        assert_eq!(
            error.to_string(),
            "video.mp4 exceeds the 8 Mb per-file limit."
        );
    }
}
