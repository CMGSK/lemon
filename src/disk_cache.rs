use std::fs::{self, File};
use std::io::{self, Read as _};
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::time::{Duration, SystemTime};

use sha2::{Digest, Sha256};

pub const BUDGET: u64 = 1 << 30;

/// Only refresh a file's mtime on cache hits once it is at least this old,
/// eliminating `futimens` metadata writes on repeated reads during scrolling.
const TOUCH_INTERVAL: Duration = Duration::from_secs(60);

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
    #[cfg(test)]
    pub fn open(dir: PathBuf, budget: u64) -> io::Result<Arc<Self>> {
        fs::create_dir_all(&dir)?;
        let cache = Arc::new(Self {
            dir,
            budget,
            used: AtomicU64::new(0),
            evicting: AtomicBool::new(false),
        });
        cache.scan_existing()?;
        Ok(cache)
    }

    /// Opens the cache directory immediately without blocking the caller on a
    /// full directory scan, reconciling `.tmp` leftovers and byte usage on a
    /// background worker thread.
    pub fn open_async(dir: PathBuf, budget: u64) -> io::Result<Arc<Self>> {
        fs::create_dir_all(&dir)?;
        let cache = Arc::new(Self {
            dir,
            budget,
            used: AtomicU64::new(0),
            evicting: AtomicBool::new(false),
        });
        let bg = cache.clone();
        crate::runtime::RUNTIME.spawn_blocking(move || {
            let _ = bg.scan_existing();
        });
        Ok(cache)
    }

    fn scan_existing(&self) -> io::Result<()> {
        let mut used = 0;
        for entry in fs::read_dir(&self.dir)? {
            let entry = entry?;
            if entry.file_name().to_string_lossy().ends_with(".tmp") {
                let _ = fs::remove_file(entry.path());
            } else if let Ok(meta) = entry.metadata() {
                used += meta.len();
            }
        }
        self.used.fetch_add(used, Ordering::Relaxed);
        Ok(())
    }

    pub fn get(&self, key: &str) -> Option<Vec<u8>> {
        let path = self.path(key);
        let mut file = File::open(&path).ok()?;
        let meta = file.metadata().ok();
        let mut bytes = Vec::with_capacity(meta.as_ref().map_or(0, |m| m.len() as usize));
        file.read_to_end(&mut bytes).ok()?;
        if let Some(modified) = meta.and_then(|m| m.modified().ok()) {
            let now = SystemTime::now();
            if now.duration_since(modified).unwrap_or_default() >= TOUCH_INTERVAL {
                let _ = file.set_modified(now);
            }
        }
        Some(bytes)
    }

    pub fn put(&self, key: &str, bytes: &[u8]) -> io::Result<()> {
        static NEXT_TMP: AtomicU64 = AtomicU64::new(0);
        let path = self.path(key);
        let unique = NEXT_TMP.fetch_add(1, Ordering::Relaxed);
        let tmp = path.with_extension(format!("{}-{unique}.tmp", std::process::id()));
        fs::write(&tmp, bytes)?;
        let replaced = fs::metadata(&path).map_or(0, |meta| meta.len());
        if let Err(error) = fs::rename(&tmp, &path) {
            fs::remove_file(&tmp).ok();
            return Err(error);
        }
        // Saturating: until the opening scan finishes, the count can be
        // lower than the file being replaced.
        let next = |used: u64| (used + bytes.len() as u64).saturating_sub(replaced);
        let used = next(self.used.update(Ordering::Relaxed, Ordering::Relaxed, next));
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
        const HEX: &[u8; 16] = b"0123456789abcdef";
        let hash = Sha256::digest(key.as_bytes());
        let mut buf = [0u8; 64];
        for (i, &byte) in hash.iter().enumerate() {
            buf[i * 2] = HEX[(byte >> 4) as usize];
            buf[i * 2 + 1] = HEX[(byte & 0x0f) as usize];
        }
        // SAFETY: `HEX` contains only ASCII bytes.
        let name = unsafe { std::str::from_utf8_unchecked(&buf) };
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
    fn rewriting_an_entry_evicts_nothing_while_the_cache_fits() {
        let dir = tempfile::tempdir().unwrap();
        let cache = DiskCache::open(dir.path().into(), 100).unwrap();
        cache.put("old", &[0; 45]).unwrap();
        cache.put("new", &[0; 50]).unwrap();
        age(&cache, "old", 200);
        cache.put("new", &[1; 50]).unwrap();
        assert!(cache.get("old").is_some(), "95 of 100 bytes evicted");
        assert_eq!(cache.get("new").unwrap()[0], 1);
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

#[cfg(test)]
mod bench {
    use std::hint::black_box;
    use std::sync::Arc;
    use std::time::Instant;

    use gpui_kit::{HeadlessAppContext, assets, init, platform};
    use serde_json::json;

    use super::*;

    #[test]
    #[ignore = "benchmark: measures DiskCache startup/read throughput, fonts::init, and EmojiFont::find"]
    fn cold_startup_benchmark() {
        let dir = tempfile::tempdir().unwrap();
        let file_count = 5_000usize;
        let payload = [42u8; 256];
        let keys: Vec<String> = (0..file_count)
            .map(|i| format!("https://media.fluxer.app/avatars/{i}/hash.webp?size=64"))
            .collect();

        // Populate 5,000 cache entries before timing startup open + reads.
        {
            let seed = DiskCache::open(dir.path().into(), BUDGET).unwrap();
            for key in &keys {
                seed.put(key, &payload).unwrap();
            }
        }

        // 1. Main-thread startup open latency (5,000 files on disk)
        let t_open = Instant::now();
        let cache = open_for_startup(dir.path().into(), BUDGET).unwrap();
        let open_ms = t_open.elapsed().as_secs_f64() * 1e3;

        // 2. 5,000 cache hit reads
        let t_get = Instant::now();
        for key in &keys {
            let bytes = cache.get(black_box(key)).expect("cache hit");
            black_box(bytes);
        }
        let get_5k_ms = t_get.elapsed().as_secs_f64() * 1e3;

        // 3. `fonts::init(cx)` main-thread blocking latency
        let mut cx = HeadlessAppContext::with_platform(
            platform::current_platform(true).text_system(),
            Arc::new(assets::AllAssets),
            platform::current_headless_renderer,
        );
        cx.update(init);
        let t_fonts = Instant::now();
        cx.update(crate::fonts::init);
        let fonts_init_ms = t_fonts.elapsed().as_secs_f64() * 1e3;

        // 4. `EmojiFont::find()` latency
        let t_emoji_font = Instant::now();
        let found = crate::emoji::EmojiFont::find().is_some();
        let emoji_font_ms = t_emoji_font.elapsed().as_secs_f64() * 1e3;

        let report = json!({
            "files": file_count,
            "disk_cache_open_ms": (open_ms * 1000.0).round() / 1000.0,
            "disk_cache_get_5k_ms": (get_5k_ms * 100.0).round() / 100.0,
            "fonts_init_ms": (fonts_init_ms * 100.0).round() / 100.0,
            "emoji_font_found": found,
            "emoji_font_find_ms": (emoji_font_ms * 100.0).round() / 100.0,
        });
        println!("BENCH {report}");
    }

    fn open_for_startup(dir: PathBuf, budget: u64) -> io::Result<Arc<DiskCache>> {
        DiskCache::open_async(dir, budget)
    }
}
