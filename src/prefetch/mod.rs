//! Fetching ahead of being asked, so a view that opens finds what it shows
//! already in, or at least on its way.
//!
//! A request is a [`Pending`]: started once, shared by everyone who waits on
//! it, and readable without waiting once it lands. A [`Prefetch`] keeps the
//! recent ones by key, so a hover can start one and the click after it picks
//! the same one up instead of sending another.

pub(crate) mod lookahead;
pub(crate) mod remembered;
use std::future::Future;
use std::time::{Duration, Instant};

use futures::future::{BoxFuture, FutureExt as _, Shared};
use gpui_kit::{Context, SharedString, Task};

use crate::prefetch::remembered::Remembered;
use crate::runtime::RUNTIME;
use fluxer_client as api;

/// A request on its way, or its result once in, through [`Shared::peek`].
pub type Pending<T> = Shared<BoxFuture<'static, Result<T, SharedString>>>;

/// Sends `request` on the API runtime. It runs to the end whether anyone
/// waits on it or not.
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
    // `Shared` records the result only when polled, and `peek` reads that.
    RUNTIME.spawn(pending.clone());
    pending
}

/// A request already answered with `value`.
fn landed<T: Clone + Send + Sync + 'static>(value: T) -> Pending<T> {
    let pending = futures::future::ready(Ok(value)).boxed().shared();
    // Polled once, so `peek` finds the result.
    pending.clone().now_or_never();
    pending
}

/// Hands `pending`'s result to `apply` on the view: right away when it is
/// already in, so nothing shows as loading for even a frame, or else once it
/// lands through the returned task. Dropping that task drops the result
/// unseen.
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

/// The latest requests by key. One sent less than `max_age` ago, or still
/// on its way, is reused rather than sent again.
pub struct Prefetch<K, V> {
    max_age: Duration,
    slots: Remembered<K, Slot<V>>,
}

struct Slot<V> {
    pending: Pending<V>,
    sent: Instant,
    /// The answer may be older than what is known since.
    outdated: bool,
    /// What the request this one replaced brought, until this one lands.
    previous: Option<V>,
}

impl<K: PartialEq, V: Clone> Prefetch<K, V> {
    pub fn new(capacity: usize, max_age: Duration) -> Self {
        Self {
            max_age,
            slots: Remembered::new(capacity),
        }
    }

    /// The request for `key`, sent with `fetch` unless a fresh one is in or
    /// on its way.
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

    /// The latest value in for `key`, however old, to show while a fresher
    /// one is fetched.
    pub fn last(&self, key: &K) -> Option<V> {
        let slot = self.slots.get(key)?;
        match slot.pending.peek() {
            Some(Ok(value)) => Some(value.clone()),
            Some(Err(_)) | None => slot.previous.clone(),
        }
    }

    /// Drops what is known for `key`, once it is known to be out of date.
    pub fn forget(&mut self, key: &K) {
        self.slots.take(key);
    }

    /// Brings what is known for `key` up to date with `revision`. An answer still
    /// on its way may or may not have it, so the next `get` asks again.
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

    /// Has every `get` ask again, keeping what is known to show meanwhile.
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

/// How long the pointer rests on something before that counts as heading
/// for it. Sweeping across a list then starts no requests.
const SETTLE: Duration = Duration::from_millis(90);

/// The pointer came onto `at`, or left it.
#[derive(Clone, Debug)]
pub struct Pointing<K> {
    pub at: K,
    pub entered: bool,
}

/// Acts on what the pointer heads for, once it settles there.
pub struct Intent<K>(Option<(K, Task<()>)>);

impl<K> Default for Intent<K> {
    fn default() -> Self {
        Self(None)
    }
}

impl<K: Clone + PartialEq + 'static> Intent<K> {
    /// Has `act` run on what `pointing` reports the pointer on, unless the
    /// pointer moves on before it settles. Leaving forgets the aim, so coming
    /// back acts again.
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
