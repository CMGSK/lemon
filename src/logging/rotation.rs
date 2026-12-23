use std::fs::{self, File, OpenOptions};
use std::io::{self, Write};
use std::path::{Path, PathBuf};

const OVERSIZED_RECORD: &[u8] =
    b"WARN lemon::logging: skipped a log record larger than the log size limit\n";

#[derive(Clone)]
pub(super) struct LogFiles {
    current: PathBuf,
    max_bytes: u64,
}

impl LogFiles {
    pub(super) fn new(directory: &Path, max_bytes: u64) -> Self {
        Self {
            current: directory.join("lemon.log"),
            max_bytes,
        }
    }

    pub(super) fn open(&self) -> io::Result<RotatingWriter> {
        if let Some(directory) = self.current.parent() {
            fs::create_dir_all(directory)?;
        }
        let lock = self.lock_file()?;
        let file = open_append(&self.current)?;
        Ok(RotatingWriter {
            files: self.clone(),
            lock,
            identity: identity(&file.metadata()?),
            file,
        })
    }

    /// Write synchronously so the record can survive a panic before the queue flushes.
    pub(super) fn append_failure(&self, record: &[u8]) -> io::Result<()> {
        if record.len() as u64 > self.max_bytes {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "oversized crash record",
            ));
        }
        // Use an independent handle in case the panicking thread owns the lock.
        let lock = self.lock_file()?;
        lock.try_lock().map_err(io::Error::from)?;
        let result = self
            .prepare(record.len() as u64)
            .and_then(|_| open_append(&self.current)?.write_all(record));
        let _ = lock.unlock();
        result
    }

    fn lock_file(&self) -> io::Result<File> {
        let mut options = OpenOptions::new();
        options.create(true).read(true).write(true).truncate(false);
        #[cfg(unix)]
        std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
        options.open(self.current.with_added_extension("lock"))
    }

    /// Under the rotation lock, return the active file's identity or None if
    /// the next write needs a fresh file. One stat checks both size and identity.
    fn prepare(&self, len: u64) -> io::Result<Option<(u64, u64)>> {
        let metadata = match fs::metadata(&self.current) {
            Ok(metadata) => metadata,
            Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(None),
            Err(error) => return Err(error),
        };
        if metadata.len().saturating_add(len) <= self.max_bytes {
            return Ok(Some(identity(&metadata)));
        }

        let latest = self.current.with_added_extension("1");
        let older = self.current.with_added_extension("2");
        match fs::rename(&latest, &older) {
            Ok(()) => {}
            Err(error) if error.kind() == io::ErrorKind::NotFound => {}
            Err(error) => return Err(error),
        }
        fs::rename(&self.current, &latest)?;
        Ok(None)
    }
}

fn identity(metadata: &fs::Metadata) -> (u64, u64) {
    use std::os::unix::fs::MetadataExt;
    (metadata.dev(), metadata.ino())
}

pub(super) struct RotatingWriter {
    files: LogFiles,
    lock: File,
    file: File,
    identity: (u64, u64),
}

impl RotatingWriter {
    fn append(&mut self, bytes: &[u8]) -> io::Result<usize> {
        let oversized = bytes.len() as u64 > self.files.max_bytes;
        let record = if oversized { OVERSIZED_RECORD } else { bytes };
        // A panic or another Lemon process may have rotated our open file.
        if self.files.prepare(record.len() as u64)? != Some(self.identity) {
            let file = open_append(&self.files.current)?;
            self.identity = identity(&file.metadata()?);
            self.file = file;
        }
        if oversized {
            self.file.write_all(record)?;
            Ok(bytes.len())
        } else {
            self.file.write(record)
        }
    }
}

impl Write for RotatingWriter {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        if bytes.is_empty() {
            return Ok(0);
        }
        self.lock.lock()?;
        let result = self.append(bytes);
        // Release immediately even if a concurrent fork inherited the handle.
        let _ = self.lock.unlock();
        result
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

fn open_append(path: &Path) -> io::Result<File> {
    let mut options = OpenOptions::new();
    options.create(true).append(true);
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
    options.open(path)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rotation_keeps_the_two_newest_backups_across_launches() {
        let directory = tempfile::tempdir().unwrap();
        let read = |name| fs::read(directory.path().join(name)).unwrap();
        let first = LogFiles::new(directory.path(), 128).open().unwrap();
        let mut writer = io::BufWriter::new(first);
        writer.write_all(&[b'a'; 128]).unwrap();
        writer.flush().unwrap();
        assert_eq!(read("lemon.log"), [b'a'; 128]);
        assert!(!directory.path().join("lemon.log.1").exists());
        drop(writer);

        let mut next = LogFiles::new(directory.path(), 128).open().unwrap();
        next.write_all(&[b'b'; 128]).unwrap();
        next.write_all(&[b'c'; 128]).unwrap();
        next.files.append_failure(b"d\n").unwrap();
        next.write_all(b"e\n").unwrap();

        assert_eq!(read("lemon.log"), b"d\ne\n");
        assert_eq!(read("lemon.log.1"), [b'c'; 128]);
        assert_eq!(read("lemon.log.2"), [b'b'; 128]);
    }

    #[test]
    fn another_writer_can_rotate_while_the_first_stays_open() {
        let directory = tempfile::tempdir().unwrap();
        let files = LogFiles::new(directory.path(), 128);
        let mut first = files.open().unwrap();
        let mut second = files.open().unwrap();
        first.write_all(&[b'a'; 128]).unwrap();
        second.write_all(b"second\n").unwrap();
        first.write_all(b"first\n").unwrap();
        assert_eq!(fs::read(&files.current).unwrap(), b"second\nfirst\n");
        assert_eq!(
            fs::read(directory.path().join("lemon.log.1")).unwrap(),
            [b'a'; 128]
        );
    }

    #[test]
    fn oversized_record_does_not_exceed_the_limit() {
        let directory = tempfile::tempdir().unwrap();
        let mut writer = LogFiles::new(directory.path(), 128).open().unwrap();
        writer.write_all(&[b'a'; 129]).unwrap();
        let log = fs::read(directory.path().join("lemon.log")).unwrap();
        assert_eq!(log, OVERSIZED_RECORD);
    }

    #[test]
    fn existing_oversized_log_is_archived_on_the_next_write() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("lemon.log");
        fs::write(&path, [b'a'; 129]).unwrap();
        let mut writer = LogFiles::new(directory.path(), 128).open().unwrap();
        writer.write_all(b"new\n").unwrap();
        assert_eq!(fs::read(path).unwrap(), b"new\n");
        assert_eq!(
            fs::read(directory.path().join("lemon.log.1")).unwrap(),
            [b'a'; 129]
        );
    }
}
