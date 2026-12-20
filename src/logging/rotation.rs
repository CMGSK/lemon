use std::fs::{self, File, OpenOptions};
use std::io::{self, Write};
use std::path::{Path, PathBuf};

const OVERSIZED_RECORD: &[u8] =
    b"WARN lemon::logging: skipped a log record larger than the log size limit\n";

#[derive(Clone)]
pub(super) struct LogFiles {
    directory: PathBuf,
    max_bytes: u64,
}

impl LogFiles {
    /// Create the log directory, active file, and lock file for rotation.
    pub(super) fn open(directory: PathBuf, max_bytes: u64) -> io::Result<Self> {
        fs::create_dir_all(&directory)?;
        let files = Self {
            directory,
            max_bytes,
        };
        files.lock_file()?;
        open_append(&files.directory.join("lemon.log"))?;
        Ok(files)
    }

    /// Write synchronously so the record can survive a panic before the queue flushes.
    pub(super) fn append_failure(&self, record: &[u8]) -> io::Result<()> {
        if record.len() as u64 > self.max_bytes {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "oversized crash record",
            ));
        }
        // A panic can happen while the writer holds the lock.
        let lock = self.lock_file()?;
        lock.try_lock().map_err(io::Error::from)?;
        let result = self
            .prepare(record.len() as u64)
            .and_then(|mut file| file.write_all(record));
        let _ = lock.unlock();
        result
    }

    fn lock_file(&self) -> io::Result<File> {
        let mut options = OpenOptions::new();
        options.create(true).read(true).write(true).truncate(false);
        #[cfg(unix)]
        std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
        options.open(self.directory.join("lemon.log.lock"))
    }

    /// Call while holding the lock file so concurrent launches rotate together.
    fn prepare(&self, len: u64) -> io::Result<File> {
        let current = self.directory.join("lemon.log");
        let file = open_append(&current)?;
        let size = file.metadata()?.len();
        if size.saturating_add(len) <= self.max_bytes {
            return Ok(file);
        }

        drop(file);
        let latest = self.directory.join("lemon.log.1");
        let older = self.directory.join("lemon.log.2");
        match fs::rename(&latest, &older) {
            Ok(()) => {}
            Err(error) if error.kind() == io::ErrorKind::NotFound => {}
            Err(error) => return Err(error),
        }
        fs::rename(&current, &latest)?;
        open_append(&current)
    }
}

impl Write for LogFiles {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        if bytes.is_empty() {
            return Ok(0);
        }
        // The appender's BufWriter batches records before taking this lock.
        let lock = self.lock_file()?;
        lock.lock()?;
        let len = bytes.len() as u64;
        let result = if len <= self.max_bytes {
            self.prepare(len).and_then(|mut file| file.write(bytes))
        } else {
            self.prepare(OVERSIZED_RECORD.len() as u64)
                .and_then(|mut file| file.write_all(OVERSIZED_RECORD))
                .map(|()| bytes.len())
        };
        // Release immediately even if a concurrent fork inherited the handle.
        let _ = lock.unlock();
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
        let first = LogFiles::open(directory.path().to_owned(), 128).unwrap();
        let mut writer = io::BufWriter::new(first);
        writer.write_all(&[b'a'; 128]).unwrap();
        writer.flush().unwrap();
        assert_eq!(read("lemon.log"), [b'a'; 128]);
        assert!(!directory.path().join("lemon.log.1").exists());
        drop(writer);

        let mut next = LogFiles::open(directory.path().to_owned(), 128).unwrap();
        next.write_all(&[b'b'; 128]).unwrap();
        next.write_all(&[b'c'; 128]).unwrap();
        next.append_failure(b"d\n").unwrap();

        assert_eq!(read("lemon.log"), b"d\n");
        assert_eq!(read("lemon.log.1"), [b'c'; 128]);
        assert_eq!(read("lemon.log.2"), [b'b'; 128]);
    }

    #[test]
    fn oversized_record_does_not_exceed_the_limit() {
        let directory = tempfile::tempdir().unwrap();
        let mut writer = LogFiles::open(directory.path().to_owned(), 128).unwrap();
        writer.write_all(&[b'a'; 129]).unwrap();
        let log = fs::read(directory.path().join("lemon.log")).unwrap();
        assert_eq!(log, OVERSIZED_RECORD);
    }

    #[test]
    fn existing_oversized_log_is_archived_on_the_next_write() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("lemon.log");
        fs::write(&path, [b'a'; 129]).unwrap();
        let mut writer = LogFiles::open(directory.path().to_owned(), 128).unwrap();
        writer.write_all(b"new\n").unwrap();
        assert_eq!(fs::read(path).unwrap(), b"new\n");
        assert_eq!(
            fs::read(directory.path().join("lemon.log.1")).unwrap(),
            [b'a'; 129]
        );
    }
}
