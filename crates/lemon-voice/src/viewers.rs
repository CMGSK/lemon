//! Counts the open views of the watched stream, so its video only comes in
//! while someone can see it.

use std::sync::{Arc, Mutex};

pub(super) struct Viewers {
    count: Mutex<usize>,
    /// Told `true` when the first view opens and `false` when the last closes.
    show: Box<dyn Fn(bool) + Send + Sync>,
}

/// Keeps the watched stream's video coming until dropped.
pub struct StreamViewer(Arc<Viewers>);

impl Viewers {
    pub(super) fn new(show: impl Fn(bool) + Send + Sync + 'static) -> Arc<Self> {
        Arc::new(Self {
            count: Mutex::new(0),
            show: Box::new(show),
        })
    }

    pub(super) fn open(self: &Arc<Self>) -> StreamViewer {
        let mut count = self.count.lock().unwrap();
        *count += 1;
        if *count == 1 {
            (self.show)(true);
        }
        StreamViewer(self.clone())
    }
}

impl Drop for StreamViewer {
    fn drop(&mut self) {
        let mut count = self.0.count.lock().unwrap();
        *count -= 1;
        if *count == 0 {
            (self.0.show)(false);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn viewers() -> (Arc<Viewers>, Arc<Mutex<Vec<bool>>>) {
        let shown = Arc::new(Mutex::new(Vec::new()));
        let viewers = Viewers::new({
            let shown = shown.clone();
            move |show| shown.lock().unwrap().push(show)
        });
        (viewers, shown)
    }

    #[test]
    fn the_stream_shows_while_any_view_is_open() {
        let (viewers, shown) = viewers();
        let first = viewers.open();
        // A view replacing another opens before the old one closes.
        let second = viewers.open();
        drop(first);
        assert_eq!(*shown.lock().unwrap(), [true]);
        drop(second);
        assert_eq!(*shown.lock().unwrap(), [true, false]);
    }
}
