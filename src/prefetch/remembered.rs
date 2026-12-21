/// The last few things kept by key, most recent last, so going back to one
/// finds it where it was left.
pub struct Remembered<K, T> {
    capacity: usize,
    items: Vec<(K, T)>,
}

impl<K: PartialEq, T> Remembered<K, T> {
    pub fn new(capacity: usize) -> Self {
        Self {
            capacity,
            items: Vec::with_capacity(capacity),
        }
    }

    /// Keeps `item` as the most recent, forgetting the oldest when full.
    pub fn keep(&mut self, key: K, item: T) {
        self.items.retain(|(kept, _)| *kept != key);
        if self.items.len() == self.capacity {
            self.items.remove(0);
        }
        self.items.push((key, item));
    }

    /// Keep the newest items and any older ones that still hold user work.
    pub fn retain_recent(&mut self, count: usize, keep: impl Fn(&T) -> bool) {
        let mut older = self.items.len().saturating_sub(count);
        self.items.retain(|(_, item)| {
            if older == 0 {
                return true;
            }
            older -= 1;
            keep(item)
        });
    }

    pub fn take(&mut self, key: &K) -> Option<T> {
        let index = self.items.iter().position(|(kept, _)| kept == key)?;
        Some(self.items.remove(index).1)
    }

    pub fn get(&self, key: &K) -> Option<&T> {
        self.items
            .iter()
            .find_map(|(kept, item)| (kept == key).then_some(item))
    }

    pub fn get_mut(&mut self, key: &K) -> Option<&mut T> {
        self.items
            .iter_mut()
            .find_map(|(kept, item)| (kept == key).then_some(item))
    }

    pub fn values_mut(&mut self) -> impl Iterator<Item = &mut T> {
        self.items.iter_mut().map(|(_, item)| item)
    }
}

#[cfg(test)]
mod tests {
    use super::Remembered;

    #[test]
    fn gives_back_what_was_kept_once() {
        let mut remembered = Remembered::new(2);
        remembered.keep(1, "first");
        assert_eq!(remembered.get(&1), Some(&"first"));
        assert_eq!(remembered.take(&1), Some("first"));
        assert_eq!(remembered.take(&1), None);
    }

    #[test]
    fn forgets_what_was_seen_longest_ago() {
        let mut remembered = Remembered::new(2);
        remembered.keep(1, "first");
        remembered.keep(2, "second");
        // Seeing the first again makes the second the oldest.
        let first = remembered.take(&1).unwrap();
        remembered.keep(1, first);
        remembered.keep(3, "third");
        assert_eq!(remembered.take(&2), None);
        assert_eq!(remembered.take(&1), Some("first"));
        assert_eq!(remembered.take(&3), Some("third"));
    }

    #[test]
    fn keeps_older_work_alongside_recent_items() {
        let mut items = Remembered::new(4);
        for id in 1..=4 {
            items.keep(id, id);
        }
        items.retain_recent(2, |id| *id == 1);
        assert_eq!(items.items, [(1, 1), (3, 3), (4, 4)]);
    }

    #[test]
    fn keeping_a_key_again_replaces_it() {
        let mut remembered = Remembered::new(2);
        remembered.keep(1, "old");
        remembered.keep(1, "new");
        remembered.keep(2, "second");
        assert_eq!(remembered.take(&1), Some("new"));
        assert_eq!(remembered.take(&2), Some("second"));
    }
}
