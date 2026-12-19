use std::collections::{HashMap, HashSet};
use std::hash::Hash;
use std::sync::Arc;
use std::time::Duration;
#[cfg(all(target_os = "linux", target_env = "gnu"))]
use std::time::Instant;

use gpui_kit::{
    App, AppContext as _, Entity, ImageCache, ImageCacheError, ImageCacheItem, RenderImage,
    Resource, Task, WeakEntity, Window, hash,
};

/// About 17 standard 400 × 300 thumbnails. Images in use can exceed
/// this budget on dense displays. DiskCache backs older history.
const BUDGET_BYTES: u64 = 8 * 1024 * 1024;
/// Tighter sub-budget for multi-frame animated images (GIFs/WebPs) so hovered
/// GIFs never evict static thumbnails or avatars.
const ANIMATED_BUDGET_BYTES: u64 = 6 * 1024 * 1024;
/// Maximum off-screen in-flight downloads kept alive while scrolling fast;
/// older scrolled-past loads are cancelled before they finish decoding.
const MAX_INFLIGHT_PENDING: usize = 4;
/// Recheck interval while visible/hovered images exceed budget or downloads
/// are still in flight, freeing off-screen images even if the window goes idle.
const RECHECK_DELAY: Duration = Duration::from_secs(1);

#[cfg(all(target_os = "linux", target_env = "gnu"))]
const MALLOC_TRIM_THRESHOLD_BYTES: u64 = 16 * 1024 * 1024;
#[cfg(all(target_os = "linux", target_env = "gnu"))]
const MALLOC_TRIM_COOLDOWN: Duration = Duration::from_secs(2);

#[cfg(all(target_os = "linux", target_env = "gnu"))]
unsafe extern "C" {
    fn malloc_trim(pad: usize) -> libc::c_int;
}

pub struct ImageLru {
    this: WeakEntity<Self>,
    items: HashMap<u64, ImageCacheItem>,
    /// Loads not yet sized. They can finish while scrolled out of view, where
    /// `load` never sees them again.
    pending: HashSet<u64>,
    lru: ByteLru<u64>,
    sweep_scheduled: bool,
    recheck: Option<Task<()>>,
    #[cfg(all(target_os = "linux", target_env = "gnu"))]
    evicted_since_trim: u64,
    #[cfg(all(target_os = "linux", target_env = "gnu"))]
    last_trim: Option<Instant>,
}

impl ImageLru {
    pub fn new(cx: &mut App) -> Entity<Self> {
        let cache = cx.new(|cx| Self {
            this: cx.weak_entity(),
            items: HashMap::new(),
            pending: HashSet::new(),
            lru: ByteLru::with_animated_budget(BUDGET_BYTES, ANIMATED_BUDGET_BYTES),
            sweep_scheduled: false,
            recheck: None,
            #[cfg(all(target_os = "linux", target_env = "gnu"))]
            evicted_since_trim: 0,
            #[cfg(all(target_os = "linux", target_env = "gnu"))]
            last_trim: None,
        });
        cx.observe_release(&cache, |cache, cx| {
            cache.recheck = None;
            for (_, item) in cache.items.drain() {
                if let Some(Ok(image)) = item.get() {
                    cx.drop_image(image, None);
                }
            }
        })
        .detach();
        cache
    }

    /// Runs before a frame is built, so no scene holds an evicted image.
    fn sweep(&mut self, window: &mut Window, cx: &mut App) {
        self.sweep_scheduled = false;
        let (items, lru) = (&self.items, &mut self.lru);
        self.pending
            .retain(|key| match items.get(key).map(ImageCacheItem::get) {
                Some(None) => true,
                Some(Some(Ok(image))) => {
                    lru.set_entry(*key, decoded_bytes(&image), image.frame_count() > 1);
                    false
                }
                Some(Some(Err(_))) => {
                    // A negative entry also retains its error and task. Give
                    // it an eviction cost so dead links cannot grow forever.
                    lru.set_entry(*key, 4096, false);
                    false
                }
                None => false,
            });
        // Cancel oldest off-screen in-flight downloads when scrolling fast so
        // dozens of scrolled-past images don't decode concurrently on workers.
        if self.pending.len() > MAX_INFLIGHT_PENDING {
            let mut stale: Vec<(u64, u64)> = self
                .pending
                .iter()
                .filter(|key| self.lru.is_stale(key))
                .filter_map(|key| self.lru.last_used(key).map(|t| (t, *key)))
                .collect();
            stale.sort_unstable_by_key(|(last_used, _)| *last_used);
            let excess = self.pending.len() - MAX_INFLIGHT_PENDING;
            for (_, key) in stale.into_iter().take(excess) {
                self.pending.remove(&key);
                self.items.remove(&key);
                self.lru.remove(&key);
            }
        }
        #[cfg(all(target_os = "linux", target_env = "gnu"))]
        let mut evicted_bytes = 0u64;
        for key in self.lru.evict_over_budget() {
            if let Some(Ok(image)) = self.items.remove(&key).and_then(|item| item.get()) {
                #[cfg(all(target_os = "linux", target_env = "gnu"))]
                {
                    evicted_bytes += decoded_bytes(&image);
                }
                cx.drop_image(image, Some(window));
            }
        }
        #[cfg(all(target_os = "linux", target_env = "gnu"))]
        if evicted_bytes > 0 {
            self.evicted_since_trim = self.evicted_since_trim.saturating_add(evicted_bytes);
            if self.evicted_since_trim >= MALLOC_TRIM_THRESHOLD_BYTES
                && self
                    .last_trim
                    .is_none_or(|t| t.elapsed() >= MALLOC_TRIM_COOLDOWN)
            {
                self.evicted_since_trim = 0;
                self.last_trim = Some(Instant::now());
                cx.background_executor()
                    .spawn(async {
                        // SAFETY: glibc `malloc_trim(0)` is MT-safe and returns
                        // freed per-thread arena pages back to the OS.
                        unsafe {
                            malloc_trim(0);
                        }
                    })
                    .detach();
            }
        }
        if self.lru.over_budget() || !self.pending.is_empty() {
            self.schedule_recheck(window, cx);
        } else {
            self.recheck = None;
        }
    }

    /// Schedules a 1-shot recheck while visible/hovered images hold the cache
    /// over budget or background loads remain pending, freeing them promptly
    /// once they finish or leave view even if the window goes idle.
    fn schedule_recheck(&mut self, window: &Window, cx: &mut App) {
        if self.recheck.is_some() {
            return;
        }
        let handle = window.window_handle();
        let this = self.this.clone();
        self.recheck = Some(cx.spawn(async move |cx| {
            cx.background_executor().timer(RECHECK_DELAY).await;
            let _ = handle.update(cx, |_, window, cx| {
                let _ = this.update(cx, |this, _| {
                    this.recheck = None;
                    if !this.sweep_scheduled && (this.lru.over_budget() || !this.pending.is_empty())
                    {
                        this.sweep_scheduled = true;
                        let next = this.this.clone();
                        window.on_next_frame(move |window, cx| {
                            next.update(cx, |this, cx| this.sweep(window, cx)).ok();
                        });
                        window.refresh();
                    }
                });
            });
        }));
    }
}

impl ImageCache for ImageLru {
    fn load(
        &mut self,
        resource: &Resource,
        window: &mut Window,
        cx: &mut App,
    ) -> Option<Result<Arc<RenderImage>, ImageCacheError>> {
        let key = hash(resource);
        self.lru.touch(key);
        let result = self
            .items
            .entry(key)
            .or_insert_with(|| ImageCacheItem::new(resource, cx))
            .use_image(window);
        if result.is_none() {
            self.pending.insert(key);
        }
        if !self.sweep_scheduled && (!self.pending.is_empty() || self.lru.needs_sweep()) {
            self.sweep_scheduled = true;
            let this = self.this.clone();
            window.on_next_frame(move |window, cx| {
                this.update(cx, |this, cx| this.sweep(window, cx)).ok();
            });
        }
        result
    }
}

fn decoded_bytes(image: &RenderImage) -> u64 {
    (0..image.frame_count())
        .map(|i| {
            let size = image.size(i);
            size.width.0.max(0) as u64 * size.height.0.max(0) as u64 * 4
        })
        .sum()
}

pub(crate) struct ByteLru<K> {
    budget: u64,
    animated_budget: u64,
    used: u64,
    animated_used: u64,
    tick: u64,
    swept_at: u64,
    /// Set to `false` when a sweep found zero evictable entries (e.g. visible
    /// GIFs alone exceed the budget), preventing a 60 Hz `O(M log M)` spin.
    sweep_needed: bool,
    entries: HashMap<K, Entry>,
}

struct Entry {
    last_used: u64,
    bytes: u64,
    animated: bool,
}

impl<K: Copy + Eq + Hash> ByteLru<K> {
    #[cfg(test)]
    pub(crate) fn new(budget: u64) -> Self {
        Self::with_animated_budget(budget, budget)
    }

    pub(crate) fn with_animated_budget(budget: u64, animated_budget: u64) -> Self {
        Self {
            budget,
            animated_budget: animated_budget.min(budget),
            used: 0,
            animated_used: 0,
            tick: 0,
            swept_at: 0,
            sweep_needed: false,
            entries: HashMap::new(),
        }
    }

    pub(crate) fn touch(&mut self, key: K) {
        self.tick += 1;
        let tick = self.tick;
        let mut inserted = false;
        self.entries
            .entry(key)
            .and_modify(|entry| entry.last_used = tick)
            .or_insert_with(|| {
                inserted = true;
                Entry {
                    last_used: tick,
                    bytes: 0,
                    animated: false,
                }
            });
        if inserted && self.over_budget() {
            self.sweep_needed = true;
        }
    }

    #[cfg(test)]
    pub(crate) fn set_size(&mut self, key: K, bytes: u64) {
        self.set_entry(key, bytes, false);
    }

    pub(crate) fn set_entry(&mut self, key: K, bytes: u64, animated: bool) {
        if let Some(entry) = self.entries.get_mut(&key) {
            self.used = self.used - entry.bytes + bytes;
            if entry.animated {
                self.animated_used -= entry.bytes;
            }
            entry.bytes = bytes;
            entry.animated = animated;
            if animated {
                self.animated_used += bytes;
            }
            if self.over_budget() {
                self.sweep_needed = true;
            }
        }
    }

    pub(crate) fn over_budget(&self) -> bool {
        self.used > self.budget || self.animated_used > self.animated_budget
    }

    pub(crate) fn is_stale(&self, key: &K) -> bool {
        self.entries
            .get(key)
            .is_some_and(|entry| entry.last_used <= self.swept_at)
    }

    pub(crate) fn last_used(&self, key: &K) -> Option<u64> {
        self.entries.get(key).map(|entry| entry.last_used)
    }

    pub(crate) fn remove(&mut self, key: &K) {
        if let Some(entry) = self.entries.remove(key) {
            self.used -= entry.bytes;
            if entry.animated {
                self.animated_used -= entry.bytes;
            }
        }
    }

    pub(crate) fn needs_sweep(&self) -> bool {
        self.over_budget() && self.sweep_needed
    }

    /// Unsized ones hold nothing yet, and evicting them would only
    /// cancel their load.
    pub(crate) fn evict_over_budget(&mut self) -> Vec<K> {
        let swept_at = std::mem::replace(&mut self.swept_at, self.tick);
        if !self.over_budget() {
            self.sweep_needed = false;
            return Vec::new();
        }
        let mut evicted = Vec::new();

        // Phase 1: trim off-screen multi-frame animated entries down to
        // `animated_budget` first so large GIFs don't evict static thumbnails.
        if self.animated_used > self.animated_budget {
            let mut animated_by_age: Vec<(u64, K)> = self
                .entries
                .iter()
                .filter(|(_, entry)| {
                    entry.animated && entry.last_used <= swept_at && entry.bytes > 0
                })
                .map(|(key, entry)| (entry.last_used, *key))
                .collect();
            animated_by_age.sort_unstable_by_key(|(last_used, _)| *last_used);
            for (_, key) in animated_by_age {
                if self.animated_used <= self.animated_budget {
                    break;
                }
                let entry = self.entries.remove(&key).expect("key came from entries");
                self.used -= entry.bytes;
                self.animated_used -= entry.bytes;
                evicted.push(key);
            }
        }

        // Phase 2: trim remaining off-screen entries down to total `budget`.
        if self.used > self.budget {
            let evictable = self
                .entries
                .values()
                .filter(|entry| entry.last_used <= swept_at && entry.bytes > 0)
                .count();
            if evictable > 0 {
                let mut by_age: Vec<(u64, K)> = Vec::with_capacity(evictable);
                for (key, entry) in &self.entries {
                    if entry.last_used <= swept_at && entry.bytes > 0 {
                        by_age.push((entry.last_used, *key));
                    }
                }
                by_age.sort_unstable_by_key(|(last_used, _)| *last_used);

                for (_, key) in by_age {
                    if self.used <= self.budget {
                        break;
                    }
                    let entry = self.entries.remove(&key).expect("key came from entries");
                    self.used -= entry.bytes;
                    if entry.animated {
                        self.animated_used -= entry.bytes;
                    }
                    evicted.push(key);
                }
            }
        }
        self.sweep_needed = false;
        evicted
    }
}

#[cfg(test)]
mod tests {
    use super::ByteLru;

    fn lru_with(budget: u64, sizes: &[(u32, u64)]) -> ByteLru<u32> {
        let mut lru = ByteLru::new(budget);
        for &(key, bytes) in sizes {
            lru.touch(key);
            lru.set_size(key, bytes);
        }
        lru.evict_over_budget();
        lru
    }

    #[test]
    fn evicts_least_recently_used_first() {
        let mut lru = lru_with(100, &[(1, 40), (2, 40), (3, 40)]);
        assert_eq!(lru.evict_over_budget(), vec![1]);
    }

    #[test]
    fn touching_makes_a_key_most_recent() {
        let mut lru = lru_with(130, &[(1, 40), (2, 40), (3, 40)]);
        lru.touch(1);
        assert!(lru.evict_over_budget().is_empty());
        lru.touch(4);
        lru.set_size(4, 40);
        assert_eq!(lru.evict_over_budget(), vec![2]);
    }

    #[test]
    fn keeps_what_the_last_frame_drew_past_the_budget() {
        let mut lru = lru_with(100, &[(1, 10)]);
        lru.touch(2);
        lru.set_size(2, 500);
        lru.touch(3);
        lru.set_size(3, 500);
        assert_eq!(lru.evict_over_budget(), vec![1]);
        assert_eq!(lru.used, 1000);
        lru.touch(2);
        lru.touch(3);
        assert!(lru.evict_over_budget().is_empty());
    }

    #[test]
    fn frees_an_oversized_image_once_it_leaves_view() {
        let mut lru = lru_with(100, &[(1, 500)]);
        lru.touch(2);
        lru.set_size(2, 10);
        assert_eq!(lru.evict_over_budget(), vec![1]);
        assert_eq!(lru.used, 10);
    }

    #[test]
    fn never_evicts_unsized_entries() {
        let mut lru = lru_with(100, &[(1, 0), (2, 80), (3, 80)]);
        assert_eq!(lru.evict_over_budget(), vec![2]);
        assert!(lru.entries.contains_key(&1));
    }

    #[test]
    fn stops_once_within_budget() {
        let mut lru = lru_with(100, &[(1, 30), (2, 30), (3, 30), (4, 30), (5, 30)]);
        assert_eq!(lru.evict_over_budget(), vec![1, 2]);
        assert_eq!(lru.used, 90);
    }

    #[test]
    fn resizing_a_key_replaces_its_cost() {
        let mut lru = lru_with(100, &[(1, 80)]);
        lru.set_size(1, 80);
        assert_eq!(lru.used, 80);
    }

    #[test]
    fn evicts_offscreen_animated_gifs_without_touching_static_images() {
        let mut lru = ByteLru::with_animated_budget(100, 30);
        lru.touch(1);
        lru.set_entry(1, 40, false); // static thumbnail
        lru.touch(2);
        lru.set_entry(2, 50, true); // hovered GIF exceeding 30 animated budget
        // First sweep: GIF is still visible on current frame -> kept, total 90 <= 100.
        assert!(lru.evict_over_budget().is_empty());
        assert!(lru.over_budget());

        // Next frame: user unhovered GIF; only static thumbnail is drawn.
        lru.touch(1);
        assert_eq!(lru.evict_over_budget(), vec![2]);
        assert!(!lru.over_budget());
        assert_eq!(lru.used, 40);
        assert_eq!(lru.animated_used, 0);
        assert!(lru.entries.contains_key(&1));
    }
}
