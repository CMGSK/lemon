use std::collections::{HashMap, HashSet};
use std::hash::Hash;
use std::sync::Arc;

use gpui_kit::{
    App, AppContext as _, Entity, ImageCache, ImageCacheError, ImageCacheItem, RenderImage,
    Resource, WeakEntity, Window, hash,
};

const BUDGET_BYTES: u64 = 256 * 1024 * 1024;

pub struct ImageLru {
    this: WeakEntity<Self>,
    items: HashMap<u64, ImageCacheItem>,
    /// Loads not yet sized. They can finish while scrolled out of view, where
    /// `load` never sees them again.
    pending: HashSet<u64>,
    lru: ByteLru<u64>,
    sweep_scheduled: bool,
}

impl ImageLru {
    pub fn new(cx: &mut App) -> Entity<Self> {
        let cache = cx.new(|cx| Self {
            this: cx.weak_entity(),
            items: HashMap::new(),
            pending: HashSet::new(),
            lru: ByteLru::new(BUDGET_BYTES),
            sweep_scheduled: false,
        });
        cx.observe_release(&cache, |cache, cx| {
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
                    lru.set_size(*key, decoded_bytes(&image));
                    false
                }
                Some(Some(Err(_))) | None => false,
            });
        for key in self.lru.evict_over_budget() {
            if let Some(Ok(image)) = self.items.remove(&key).and_then(|item| item.get()) {
                cx.drop_image(image, Some(window));
            }
        }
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
    used: u64,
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
}

impl<K: Copy + Eq + Hash> ByteLru<K> {
    pub(crate) fn new(budget: u64) -> Self {
        Self {
            budget,
            used: 0,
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
                }
            });
        if inserted && self.over_budget() {
            self.sweep_needed = true;
        }
    }

    pub(crate) fn set_size(&mut self, key: K, bytes: u64) {
        if let Some(entry) = self.entries.get_mut(&key) {
            self.used = self.used - entry.bytes + bytes;
            entry.bytes = bytes;
            if self.over_budget() {
                self.sweep_needed = true;
            }
        }
    }

    fn over_budget(&self) -> bool {
        self.used > self.budget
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
        // Fast check: count evictable entries before allocating/sorting.
        let evictable = self
            .entries
            .values()
            .filter(|entry| entry.last_used <= swept_at && entry.bytes > 0)
            .count();
        if evictable == 0 {
            self.sweep_needed = false;
            return Vec::new();
        }
        let mut by_age: Vec<(u64, K)> = Vec::with_capacity(evictable);
        for (key, entry) in &self.entries {
            if entry.last_used <= swept_at && entry.bytes > 0 {
                by_age.push((entry.last_used, *key));
            }
        }
        by_age.sort_unstable_by_key(|(last_used, _)| *last_used);

        let mut evicted = Vec::new();
        for (_, key) in by_age {
            if !self.over_budget() {
                break;
            }
            let entry = self.entries.remove(&key).expect("key came from entries");
            self.used -= entry.bytes;
            evicted.push(key);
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
}
