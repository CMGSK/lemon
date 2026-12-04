use std::fs::{self, File};
use std::io;
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::time::SystemTime;

use sha2::{Digest, Sha256};

pub const BUDGET: u64 = 1 << 30;

const SIGNED_PARAMS: [&str; 4] = ["ex", "is", "hm", "uc"];

pub struct DiskCache {
    dir: PathBuf,
    budget: u64,
    used: AtomicU64,
    evicting: AtomicBool,
}

pub fn cache_key(url: &str) -> String {
    let Some((base, query)) = url.split_once('?') else {
        return url.to_owned();
    };
    fn name(param: &str) -> &str {
        param.split_once('=').map_or(param, |(name, _)| name)
    }
    if !query.split('&').any(|param| name(param) == "hm") {
        return url.to_owned();
    }
    let kept: Vec<&str> = query
        .split('&')
        .filter(|param| !SIGNED_PARAMS.contains(&name(param)))
        .collect();
    if kept.is_empty() {
        base.to_owned()
    } else {
        format!("{base}?{}", kept.join("&"))
    }
}

impl DiskCache {
    pub fn open(dir: PathBuf, budget: u64) -> io::Result<Arc<Self>> {
        fs::create_dir_all(&dir)?;
        let mut used = 0;
        for entry in fs::read_dir(&dir)? {
            let entry = entry?;
            if entry.file_name().to_string_lossy().ends_with(".tmp") {
                fs::remove_file(entry.path())?;
            } else {
                used += entry.metadata()?.len();
            }
        }
        Ok(Arc::new(Self {
            dir,
            budget,
            used: AtomicU64::new(used),
            evicting: AtomicBool::new(false),
        }))
    }

    pub fn get(&self, key: &str) -> Option<Vec<u8>> {
        let path = self.path(key);
        let bytes = fs::read(&path).ok()?;
        File::open(&path)
            .and_then(|file| file.set_modified(SystemTime::now()))
            .ok();
        Some(bytes)
    }

    pub fn put(&self, key: &str, bytes: &[u8]) -> io::Result<()> {
        static NEXT_TMP: AtomicU64 = AtomicU64::new(0);
        let path = self.path(key);
        let unique = NEXT_TMP.fetch_add(1, Ordering::Relaxed);
        let tmp = path.with_extension(format!("{}-{unique}.tmp", std::process::id()));
        fs::write(&tmp, bytes)?;
        if let Err(error) = fs::rename(&tmp, &path) {
            fs::remove_file(&tmp).ok();
            return Err(error);
        }
        let used = self.used.fetch_add(bytes.len() as u64, Ordering::Relaxed) + bytes.len() as u64;
        if used > self.budget
            && self
                .evicting
                .compare_exchange(false, true, Ordering::Acquire, Ordering::Relaxed)
                .is_ok()
        {
            let result = self.evict();
            self.evicting.store(false, Ordering::Release);
            result?;
        }
        Ok(())
    }

    fn evict(&self) -> io::Result<()> {
        let mut files = Vec::new();
        let mut total = 0;
        for entry in fs::read_dir(&self.dir)? {
            let entry = entry?;
            if entry.file_name().to_string_lossy().ends_with(".tmp") {
                continue;
            }
            let metadata = entry.metadata()?;
            total += metadata.len();
            files.push((metadata.modified()?, metadata.len(), entry.path()));
        }
        files.sort_unstable_by_key(|(modified, ..)| *modified);
        let target = self.budget - self.budget / 10;
        for (_, len, path) in files {
            if total <= target {
                break;
            }
            if fs::remove_file(path).is_ok() {
                total -= len;
            }
        }
        self.used.store(total, Ordering::Relaxed);
        Ok(())
    }

    fn path(&self, key: &str) -> PathBuf {
        let hash = Sha256::digest(key.as_bytes());
        let name: String = hash.iter().map(|byte| format!("{byte:02x}")).collect();
        self.dir.join(name)
    }
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use super::*;

    const IMAGE: &str = "https://media.fluxer.app/attachments/1/2/cat.png";

    fn age(cache: &DiskCache, key: &str, seconds: u64) {
        File::open(cache.path(key))
            .unwrap()
            .set_modified(SystemTime::now() - Duration::from_secs(seconds))
            .unwrap();
    }

    #[test]
    fn key_drops_signature_params_and_keeps_the_rest_in_order() {
        let url =
            format!("{IMAGE}?ex=1&width=64&is=2&height=32&hm=3&format=webp&uc=4&animated=true");
        assert_eq!(
            cache_key(&url),
            format!("{IMAGE}?width=64&height=32&format=webp&animated=true")
        );
        assert_eq!(cache_key(&format!("{IMAGE}?ex=1&hm=2")), IMAGE);
    }

    #[test]
    fn two_signatures_of_one_image_share_a_key() {
        assert_eq!(
            cache_key(&format!("{IMAGE}?width=64&ex=1&is=2&hm=3")),
            cache_key(&format!("{IMAGE}?width=64&ex=9&is=8&hm=7")),
        );
    }

    #[test]
    fn unsigned_urls_keep_their_whole_query() {
        let url = "https://example.test/image?is=cat&ex=1";
        assert_eq!(cache_key(url), url);
        assert_ne!(
            cache_key(url),
            cache_key("https://example.test/image?is=dog&ex=1")
        );
    }

    #[test]
    fn two_sizes_of_one_image_have_different_keys() {
        assert_ne!(
            cache_key(&format!("{IMAGE}?width=64&ex=1&hm=2")),
            cache_key(&format!("{IMAGE}?width=128&ex=1&hm=2")),
        );
    }

    #[test]
    fn put_then_get_round_trips_the_bytes() {
        let dir = tempfile::tempdir().unwrap();
        let cache = DiskCache::open(dir.path().into(), BUDGET).unwrap();
        assert_eq!(cache.get("a"), None);
        cache.put("a", b"png bytes").unwrap();
        assert_eq!(cache.get("a").as_deref(), Some(&b"png bytes"[..]));
    }

    #[test]
    fn eviction_removes_the_least_recently_used_first() {
        let dir = tempfile::tempdir().unwrap();
        let cache = DiskCache::open(dir.path().into(), 25).unwrap();
        cache.put("old", &[0; 10]).unwrap();
        cache.put("new", &[0; 10]).unwrap();
        age(&cache, "old", 200);
        age(&cache, "new", 100);
        cache.put("third", &[0; 10]).unwrap();
        assert_eq!(cache.get("old"), None);
        assert!(cache.get("new").is_some());
        assert!(cache.get("third").is_some());
    }

    #[test]
    fn get_refreshes_recency() {
        let dir = tempfile::tempdir().unwrap();
        let cache = DiskCache::open(dir.path().into(), 25).unwrap();
        cache.put("read", &[0; 10]).unwrap();
        cache.put("unread", &[0; 10]).unwrap();
        age(&cache, "read", 200);
        age(&cache, "unread", 100);
        assert!(cache.get("read").is_some());
        cache.put("third", &[0; 10]).unwrap();
        assert!(cache.get("read").is_some());
        assert_eq!(cache.get("unread"), None);
    }

    #[test]
    fn open_deletes_leftover_tmp_files_and_counts_existing_bytes() {
        let dir = tempfile::tempdir().unwrap();
        fs::write(dir.path().join("abc.1-0.tmp"), [0; 100]).unwrap();
        fs::write(dir.path().join("kept"), [0; 10]).unwrap();
        File::open(dir.path().join("kept"))
            .unwrap()
            .set_modified(SystemTime::now() - Duration::from_secs(100))
            .unwrap();
        let cache = DiskCache::open(dir.path().into(), 15).unwrap();
        assert!(!dir.path().join("abc.1-0.tmp").exists());
        assert!(dir.path().join("kept").exists());
        cache.put("new", &[0; 10]).unwrap();
        assert!(!dir.path().join("kept").exists());
    }
}
