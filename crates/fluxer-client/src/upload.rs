use std::fs::Metadata;
use std::os::unix::fs::MetadataExt as _;
use std::path::PathBuf;

use bytes::Bytes;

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
