//! A file or pasted image to send with a message, streamed from disk and
//! checked to be the one that was chosen.

use std::fs::Metadata;
use std::os::unix::fs::MetadataExt as _;
use std::path::{Path, PathBuf};

use bytes::Bytes;
use futures::stream;
use reqwest::Body;
use reqwest::multipart::Part;
use tokio::fs::File;
use tokio::io::AsyncReadExt as _;

use crate::{Error, Result};

const UPLOAD_CHUNK_BYTES: u64 = 64 * 1024;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AttachmentUpload {
    pub filename: String,
    pub content_type: &'static str,
    pub(super) source: AttachmentSource,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) enum AttachmentSource {
    File(PathBuf, AttachmentFileMetadata),
    Bytes(Bytes),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct AttachmentFileMetadata {
    size: u64,
    device: u64,
    inode: u64,
    modified: (i64, i64),
    changed: (i64, i64),
}

impl From<&Metadata> for AttachmentFileMetadata {
    fn from(metadata: &Metadata) -> Self {
        Self {
            size: metadata.len(),
            device: metadata.dev(),
            inode: metadata.ino(),
            modified: (metadata.mtime(), metadata.mtime_nsec()),
            changed: (metadata.ctime(), metadata.ctime_nsec()),
        }
    }
}

impl AttachmentUpload {
    pub fn new(
        filename: String,
        content_type: &'static str,
        path: PathBuf,
        metadata: &Metadata,
    ) -> Self {
        Self {
            filename,
            content_type,
            source: AttachmentSource::File(path, metadata.into()),
        }
    }

    pub fn from_bytes(filename: String, content_type: &'static str, bytes: Vec<u8>) -> Self {
        Self {
            filename,
            content_type,
            source: AttachmentSource::Bytes(bytes.into()),
        }
    }

    pub fn size(&self) -> u64 {
        match &self.source {
            AttachmentSource::File(_, metadata) => metadata.size,
            AttachmentSource::Bytes(bytes) => bytes.len() as u64,
        }
    }
}

impl AttachmentUpload {
    pub async fn validate_for_upload(&self) -> Result<()> {
        if let AttachmentSource::File(path, metadata) = &self.source {
            self.open_for_upload(path, metadata).await?;
        }
        Ok(())
    }

    async fn open_for_upload(
        &self,
        path: &Path,
        metadata: &AttachmentFileMetadata,
    ) -> Result<File> {
        let file = File::open(path)
            .await
            .map_err(|error| self.read_error(error))?;
        self.verify_file(&file, metadata).await?;
        Ok(file)
    }

    pub(super) async fn multipart_part(&self) -> Result<Part> {
        let part = match &self.source {
            AttachmentSource::File(path, metadata) => {
                let file = self.open_for_upload(path, metadata).await?;
                self.file_part(file, metadata.clone())
            }
            AttachmentSource::Bytes(bytes) => Part::stream(bytes.clone()),
        };
        Ok(part
            .file_name(self.filename.clone())
            .mime_str(self.content_type)?)
    }

    fn file_part(&self, file: File, metadata: AttachmentFileMetadata) -> Part {
        let chunks = stream::try_unfold(
            (file, self.clone(), metadata, self.size()),
            |(mut file, upload, metadata, remaining)| async move {
                if remaining == 0 {
                    // Recheck before reqwest writes the closing multipart boundary.
                    upload.verify_file(&file, &metadata).await?;
                    return Ok::<_, Error>(None);
                }
                let chunk_size = remaining.min(UPLOAD_CHUNK_BYTES);
                let mut chunk = vec![0; chunk_size as usize];
                file.read_exact(&mut chunk)
                    .await
                    .map_err(|error| upload.read_error(error))?;
                Ok(Some((
                    chunk,
                    (file, upload, metadata, remaining - chunk_size),
                )))
            },
        );
        Part::stream_with_length(Body::wrap_stream(chunks), self.size())
    }

    async fn verify_file(&self, file: &File, expected: &AttachmentFileMetadata) -> Result<()> {
        let metadata = file
            .metadata()
            .await
            .map_err(|error| self.read_error(error))?;
        if *expected != AttachmentFileMetadata::from(&metadata) {
            return Err(Error::AttachmentChanged {
                filename: self.filename.clone(),
            });
        }
        Ok(())
    }

    fn read_error(&self, source: std::io::Error) -> Error {
        Error::AttachmentRead {
            filename: self.filename.clone(),
            source: source.into(),
        }
    }
}

#[cfg(test)]
mod tests {
    use futures::TryStreamExt as _;
    use reqwest::multipart::Form;

    use super::*;

    #[tokio::test]
    async fn multipart_upload_streams_the_file_from_the_start_on_each_attempt() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("clip.mp4");
        let data = vec![0xA5; UPLOAD_CHUNK_BYTES as usize + 1];
        std::fs::write(&path, &data).unwrap();
        let metadata = path.metadata().unwrap();
        let upload = AttachmentUpload::new("clip.mp4".into(), "video/mp4", path, &metadata);

        for _ in 0..2 {
            let part = upload.multipart_part().await.unwrap();
            let chunks: Vec<_> = Form::new()
                .part("files[0]", part)
                .into_stream()
                .try_collect()
                .await
                .unwrap();
            assert!(
                chunks
                    .iter()
                    .all(|chunk| chunk.len() <= UPLOAD_CHUNK_BYTES as usize)
            );
            let body: Vec<_> = chunks.into_iter().flatten().collect();
            assert!(body.windows(data.len()).any(|window| window == data));
        }
    }

    #[tokio::test]
    async fn multipart_upload_refuses_a_replaced_or_missing_file() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("notes.txt");
        std::fs::write(&path, b"old").unwrap();
        let metadata = path.metadata().unwrap();
        let upload =
            AttachmentUpload::new("notes.txt".into(), "text/plain", path.clone(), &metadata);

        let replacement = directory.path().join("replacement.txt");
        std::fs::write(&replacement, b"new").unwrap();
        std::fs::rename(replacement, &path).unwrap();
        assert!(matches!(
            upload.multipart_part().await,
            Err(Error::AttachmentChanged { .. })
        ));

        std::fs::remove_file(path).unwrap();
        assert!(matches!(
            upload.multipart_part().await,
            Err(Error::AttachmentRead { source, .. }) if source.kind() == std::io::ErrorKind::NotFound
        ));
    }

    #[tokio::test]
    async fn multipart_upload_reports_changes_after_opening() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("notes.txt");
        std::fs::write(&path, b"old").unwrap();
        let metadata = path.metadata().unwrap();
        let upload =
            AttachmentUpload::new("notes.txt".into(), "text/plain", path.clone(), &metadata);
        let part = upload.multipart_part().await.unwrap();

        std::fs::write(path, b"now longer").unwrap();
        let result = Form::new()
            .part("files[0]", part)
            .into_stream()
            .try_collect::<Vec<_>>()
            .await;
        let error = Error::from(result.unwrap_err());
        assert!(matches!(error, Error::Network(_)));
        let error = Error::from_upload_request(error);
        assert!(matches!(error, Error::AttachmentChanged { .. }));
        assert_eq!(
            error.to_string(),
            "Attachment notes.txt changed since it was selected. Remove and attach it again."
        );
    }

    #[tokio::test]
    async fn multipart_upload_reuses_clipboard_bytes_on_retry() {
        let bytes = b"\x89PNG\r\n\x1a\n";
        let upload =
            AttachmentUpload::from_bytes("clipboard.png".into(), "image/png", bytes.to_vec());
        upload.validate_for_upload().await.unwrap();
        for _ in 0..2 {
            let part = upload.multipart_part().await.unwrap();
            let body = Form::new()
                .part("files[0]", part)
                .into_stream()
                .try_collect::<Vec<_>>()
                .await
                .unwrap()
                .concat();
            assert!(body.windows(bytes.len()).any(|part| part == bytes));
            assert!(
                body.windows(b"image/png".len())
                    .any(|part| part == b"image/png")
            );
        }
    }
}
