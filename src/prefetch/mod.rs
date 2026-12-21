pub(crate) mod lookahead;
pub(crate) mod remembered;
use std::future::Future;
use std::time::{Duration, Instant};

use futures::future::{BoxFuture, FutureExt as _, Shared};
use gpui_kit::{Context, SharedString, Task};

use crate::prefetch::remembered::Remembered;
use crate::runtime::RUNTIME;
use fluxer_client as api;

pub type Pending<T> = Shared<BoxFuture<'static, Result<T, SharedString>>>;

pub fn request<T>(request: impl Future<Output = api::Result<T>> + Send + 'static) -> Pending<T>
where
    T: Clone + Send + Sync + 'static,
{
    let handle = RUNTIME.spawn(request);
    let pending = async move {
        handle
            .await
            .unwrap_or_else(|error| Err(error.into()))
            .map_err(|error| SharedString::from(error.to_string()))
    }
    .boxed()
    .shared();
    // `Shared` only stores the result once polled, and `peek` reads that.
    RUNTIME.spawn(pending.clone());
    pending
}

fn landed<T: Clone + Send + Sync + 'static>(value: T) -> Pending<T> {
    let pending = futures::future::ready(Ok(value)).boxed().shared();
    pending.clone().now_or_never();
    pending
}

pub fn deliver<V: 'static, T: Clone + 'static>(
    view: &mut V,
    pending: Pending<T>,
    cx: &mut Context<V>,
    apply: impl FnOnce(&mut V, Result<T, SharedString>, &mut Context<V>) + 'static,
) -> Option<Task<()>> {
    if let Some(result) = pending.peek() {
        apply(view, result.clone(), cx);
        return None;
    }
    Some(cx.spawn(async move |view, cx| {
        let result = pending.await;
        view.update(cx, |view, cx| apply(view, result, cx)).ok();
    }))
}

pub struct Prefetch<K, V> {
    max_age: Duration,
    slots: Remembered<K, Slot<V>>,
}

struct Slot<V> {
    pending: Pending<V>,
    sent: Instant,
    outdated: bool,
    previous: Option<V>,
}

impl<K: PartialEq, V: Clone> Prefetch<K, V> {
    pub fn new(capacity: usize, max_age: Duration) -> Self {
        Self {
            max_age,
            slots: Remembered::new(capacity),
        }
    }

    pub fn get(&mut self, key: K, fetch: impl FnOnce() -> Pending<V>) -> Pending<V> {
        if let Some(slot) = self.slots.get(&key)
            && self.reusable(slot)
        {
            return slot.pending.clone();
        }
        let previous = self.last(&key);
        let pending = fetch();
        self.slots.keep(
            key,
            Slot {
                pending: pending.clone(),
                sent: Instant::now(),
                outdated: false,
                previous,
            },
        );
        pending
    }

    pub fn last(&self, key: &K) -> Option<V> {
        let slot = self.slots.get(key)?;
        match slot.pending.peek() {
            Some(Ok(value)) => Some(value.clone()),
            Some(Err(_)) | None => slot.previous.clone(),
        }
    }

    pub fn forget(&mut self, key: &K) {
        self.slots.take(key);
    }

    pub fn revise(&mut self, key: &K, revision: impl FnOnce(&mut V))
    where
        V: Send + Sync + 'static,
    {
        let Some(slot) = self.slots.get_mut(key) else {
            return;
        };
        if let Some(Ok(value)) = slot.pending.peek() {
            let mut value = value.clone();
            revision(&mut value);
            slot.pending = landed(value);
            return;
        }
        slot.outdated = true;
        if let Some(previous) = &mut slot.previous {
            revision(previous);
        }
    }

    pub fn outdate(&mut self) {
        for slot in self.slots.values_mut() {
            slot.outdated = true;
        }
    }

    fn reusable(&self, slot: &Slot<V>) -> bool {
        if slot.outdated {
            return false;
        }
        match slot.pending.peek() {
            None => true,
            Some(Ok(_)) => slot.sent.elapsed() < self.max_age,
            Some(Err(_)) => false,
        }
    }
}

const SETTLE: Duration = Duration::from_millis(90);

#[derive(Clone, Debug)]
pub struct Pointing<K> {
    pub at: K,
    pub entered: bool,
}

pub struct Intent<K>(Option<(K, Task<()>)>);

impl<K> Default for Intent<K> {
    fn default() -> Self {
        Self(None)
    }
}

impl<K: Clone + PartialEq + 'static> Intent<K> {
    pub fn follow<V: 'static>(
        &mut self,
        pointing: &Pointing<K>,
        cx: &mut Context<V>,
        act: impl FnOnce(&mut V, K, &mut Context<V>) + 'static,
    ) {
        let aimed = self.0.as_ref().is_some_and(|(at, _)| *at == pointing.at);
        match (pointing.entered, aimed) {
            (true, true) | (false, false) => {}
            (false, true) => self.0 = None,
            (true, false) => {
                let at = pointing.at.clone();
                let task = cx.spawn(async move |view, cx| {
                    cx.background_executor().timer(SETTLE).await;
                    view.update(cx, |view, cx| act(view, at, cx)).ok();
                });
                self.0 = Some((pointing.at.clone(), task));
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use std::cell::Cell;
    use std::time::Duration;

    use futures::executor::block_on;

    use super::{Prefetch, request};
    use fluxer_client as api;

    fn ready(value: u32) -> super::Pending<u32> {
        let pending = request(async move { Ok(value) });
        block_on(pending.clone()).unwrap();
        pending
    }

    fn failed() -> super::Pending<u32> {
        let pending = request(async { Err(api::Error::SessionExpired) });
        block_on(pending.clone()).unwrap_err();
        pending
    }

    #[test]
    fn a_request_on_its_way_is_shared() {
        let (send, receive) = tokio::sync::oneshot::channel::<u32>();
        let mut prefetch = Prefetch::new(4, Duration::from_secs(60));
        let sent = Cell::new(0);
        let fetch = || {
            sent.set(sent.get() + 1);
            request(async move { Ok(receive.await.unwrap()) })
        };
        let first = prefetch.get("a", fetch);
        let second = prefetch.get("a", || unreachable!("already on its way"));
        send.send(7).unwrap();
        assert_eq!(block_on(first), Ok(7));
        assert_eq!(block_on(second), Ok(7));
        assert_eq!(sent.get(), 1);
    }

    #[test]
    fn a_fresh_result_is_reused_and_a_stale_one_fetched_again() {
        let mut fresh = Prefetch::new(4, Duration::from_secs(60));
        drop(fresh.get("a", || ready(1)));
        let reused = fresh.get("a", || unreachable!("still fresh"));
        assert_eq!(reused.peek(), Some(&Ok(1)));

        let mut stale = Prefetch::new(4, Duration::ZERO);
        drop(stale.get("a", || ready(1)));
        assert_eq!(stale.get("a", || ready(2)).peek(), Some(&Ok(2)));
    }

    #[test]
    fn a_failure_is_fetched_again() {
        let mut prefetch = Prefetch::new(4, Duration::from_secs(60));
        drop(prefetch.get("a", failed));
        assert_eq!(prefetch.last(&"a"), None);
        assert_eq!(prefetch.get("a", || ready(3)).peek(), Some(&Ok(3)));
    }

    #[test]
    fn the_last_value_shows_while_a_fresher_one_is_fetched() {
        let (_send, receive) = tokio::sync::oneshot::channel::<u32>();
        let mut prefetch = Prefetch::new(4, Duration::ZERO);
        drop(prefetch.get("a", || ready(1)));
        drop(prefetch.get("a", || request(async move { Ok(receive.await.unwrap()) })));
        assert_eq!(prefetch.last(&"a"), Some(1));
    }

    #[test]
    fn a_revision_changes_what_landed_without_asking_again() {
        let mut prefetch = Prefetch::new(4, Duration::from_secs(60));
        drop(prefetch.get("a", || ready(1)));
        prefetch.revise(&"a", |value| *value += 10);
        prefetch.revise(&"unknown", |_| unreachable!("nothing to revise"));
        let revised = prefetch.get("a", || unreachable!("still fresh"));
        assert_eq!(revised.peek(), Some(&Ok(11)));
    }

    #[test]
    fn an_answer_on_its_way_during_a_revision_is_asked_for_again() {
        let (_send, receive) = tokio::sync::oneshot::channel::<u32>();
        let mut prefetch = Prefetch::new(4, Duration::ZERO);
        drop(prefetch.get("a", || ready(1)));
        drop(prefetch.get("a", || request(async move { Ok(receive.await.unwrap()) })));
        prefetch.revise(&"a", |value| *value += 10);
        assert_eq!(prefetch.last(&"a"), Some(11));
        assert_eq!(prefetch.get("a", || ready(2)).peek(), Some(&Ok(2)));
    }

    #[test]
    fn an_outdated_value_still_shows_while_it_is_asked_for_again() {
        let mut prefetch = Prefetch::new(4, Duration::from_secs(60));
        drop(prefetch.get("a", || ready(1)));
        prefetch.outdate();
        assert_eq!(prefetch.last(&"a"), Some(1));
        assert_eq!(prefetch.get("a", || ready(2)).peek(), Some(&Ok(2)));
    }

    #[test]
    fn forgetting_drops_the_result() {
        let mut prefetch = Prefetch::new(4, Duration::from_secs(60));
        drop(prefetch.get("a", || ready(1)));
        prefetch.forget(&"a");
        assert_eq!(prefetch.last(&"a"), None);
        assert_eq!(prefetch.get("a", || ready(2)).peek(), Some(&Ok(2)));
    }
}
