//! A channel's messages as the reader sees them: what was sent, in order,
//! followed by what this client is still sending.

use std::collections::{HashSet, VecDeque};
use std::ops::Range;
use std::sync::Arc;

use fluxer_model::{Message, MessageId, UserId};

/// Ties a send to its echo: the server repeats it on the message it makes.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct Nonce(Arc<str>);

impl Nonce {
    pub fn new(value: impl Into<Arc<str>>) -> Self {
        Self(value.into())
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Delivery {
    Sent(MessageId),
    Sending(Nonce),
    Failed { nonce: Nonce, error: Arc<str> },
}

impl Delivery {
    pub fn id(&self) -> Option<&MessageId> {
        match self {
            Self::Sent(id) => Some(id),
            Self::Sending(_) | Self::Failed { .. } => None,
        }
    }

    pub fn nonce(&self) -> Option<&Nonce> {
        match self {
            Self::Sent(_) => None,
            Self::Sending(nonce) | Self::Failed { nonce, .. } => Some(nonce),
        }
    }
}

/// How one operation moved the log, for a list view to follow.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Change {
    Inserted(usize),
    Replaced(usize),
    Removed(usize),
}

/// One message, and what the view made of it.
pub struct Slot<T> {
    pub delivery: Delivery,
    author: UserId,
    pub item: T,
}

/// A channel's messages, each carrying the view's `T`. Operations that take
/// a message also take `build`, which makes its `T`, and get the `T` it
/// replaces when there is one.
pub struct MessageLog<T> {
    slots: VecDeque<Slot<T>>,
    /// The sent messages held, so a lookup for one never held skips the walk.
    known: HashSet<MessageId>,
    /// Sends still in `slots`, so a live message skips the nonce walk when 0.
    pending: usize,
}

impl<T> Default for MessageLog<T> {
    fn default() -> Self {
        Self {
            slots: VecDeque::new(),
            known: HashSet::new(),
            pending: 0,
        }
    }
}

impl<T> MessageLog<T> {
    pub fn is_empty(&self) -> bool {
        self.slots.is_empty()
    }

    pub fn len(&self) -> usize {
        self.slots.len()
    }

    pub fn get(&self, index: usize) -> Option<&Slot<T>> {
        self.slots.get(index)
    }

    pub fn iter(&self) -> impl DoubleEndedIterator<Item = &Slot<T>> {
        self.slots.iter()
    }

    /// The views' items, which they may redraw; what was sent stays put.
    pub fn items_mut(&mut self) -> impl Iterator<Item = &mut T> {
        self.slots.iter_mut().map(|slot| &mut slot.item)
    }

    pub fn index_of(&self, id: &MessageId) -> Option<usize> {
        self.find(id)
    }

    /// The item of sent message `id`, with its index.
    pub fn item_mut(&mut self, id: &MessageId) -> Option<(usize, &mut T)> {
        let index = self.find_known(id)?;
        Some((index, &mut self.slots[index].item))
    }

    pub fn item(&self, id: &MessageId) -> Option<&T> {
        Some(&self.slots[self.find_known(id)?].item)
    }

    pub fn oldest_id(&self) -> Option<MessageId> {
        self.slots
            .iter()
            .find_map(|slot| slot.delivery.id())
            .copied()
    }

    pub fn newest_id(&self) -> Option<MessageId> {
        self.slots
            .iter()
            .rev()
            .find_map(|slot| slot.delivery.id())
            .copied()
    }

    /// Discards a contiguous range of sent messages at one edge, until at
    /// most `limit` sent ones are left. A send or failed draft stays.
    pub fn trim(&mut self, limit: usize, from_front: bool) -> Range<usize> {
        let excess = self.known.len().saturating_sub(limit);
        let range = if from_front {
            let count = self
                .slots
                .iter()
                .take(excess)
                .take_while(|slot| slot.delivery.id().is_some())
                .count();
            0..count
        } else {
            // Keep the live tail connected until pending sends settle.
            if self.pending != 0 {
                return 0..0;
            }
            self.len() - excess..self.len()
        };
        for slot in self.slots.drain(range.clone()) {
            let id = slot.delivery.id().expect("only sent messages are trimmed");
            self.known.remove(id);
        }
        range
    }

    /// Adds `page`, older history oldest first, at the front, returning how
    /// many of its messages were new.
    pub fn prepend(&mut self, page: Vec<Message>, mut build: impl FnMut(Message) -> T) -> usize {
        let mut fresh = Vec::with_capacity(page.len());
        for message in page {
            if self.known.insert(message.id) {
                fresh.push(Self::sent(message, &mut build));
            }
        }
        let count = fresh.len();
        self.slots.reserve(count);
        for slot in fresh.into_iter().rev() {
            self.slots.push_front(slot);
        }
        count
    }

    /// Brings the latest messages in line with `page`, the newest ones
    /// oldest first, for when live events may have been missed. `whole`
    /// says `page` is the channel's entire history, and `shows` whether an
    /// item already shows a message as it is now.
    ///
    /// `None` when `page` doesn't reach back to a message already here, so
    /// some may be missing in between: start again from `page` instead.
    pub fn catch_up(
        &mut self,
        page: &[Message],
        whole: bool,
        shows: impl Fn(&T, &Message) -> bool,
        mut build: impl FnMut(Message, Option<&mut T>) -> T,
    ) -> Option<Vec<Change>> {
        let overlap = match page.first() {
            _ if whole => 0,
            Some(oldest) => self.find(&oldest.id)?,
            None => return None,
        };
        let current: HashSet<&MessageId> = page.iter().map(|message| &message.id).collect();
        let mut changes = Vec::new();
        // Back to front, so each index still holds when the change is applied.
        for index in (overlap..self.slots.len()).rev() {
            if let Some(id) = self.slots[index].delivery.id()
                && !current.contains(id)
            {
                self.known.remove(id);
                self.slots.remove(index);
                changes.push(Change::Removed(index));
            }
        }
        for message in page {
            let change = match self.find(&message.id) {
                Some(index) if shows(&self.slots[index].item, message) => continue,
                Some(_) => self.update(message.clone(), &mut build),
                None => Some(self.receive(message.clone(), &mut build)),
            };
            changes.extend(change);
        }
        Some(changes)
    }

    /// Starts over from `page`, oldest first, keeping only what is still
    /// being sent.
    pub fn restart(&mut self, page: Vec<Message>, build: impl FnMut(Message) -> T) {
        self.slots.retain(|slot| slot.delivery.id().is_none());
        self.pending = self.slots.len();
        self.known.clear();
        self.prepend(page, build);
    }

    /// A message that was just created, which may be the echo of a send.
    pub fn receive(
        &mut self,
        message: Message,
        build: impl FnOnce(Message, Option<&mut T>) -> T,
    ) -> Change {
        if self.pending > 0
            && let Some(nonce) = message.nonce.as_deref()
            && let Some(index) = self.slots.iter().rposition(|slot| {
                slot.author == message.author.id
                    && slot
                        .delivery
                        .nonce()
                        .is_some_and(|own| own.as_str() == nonce)
            })
        {
            return self.settle(index, message, build);
        }
        if self.known.contains(&message.id)
            && let Some(index) = self.find(&message.id)
        {
            self.replace(index, message, build);
            return Change::Replaced(index);
        }
        let index = if self.pending == 0 {
            self.slots.len()
        } else {
            self.slots
                .iter()
                .rposition(|slot| slot.delivery.id().is_some())
                .map_or(0, |last_sent| last_sent + 1)
        };
        self.known.insert(message.id);
        let slot = Self::sent(message, |message| build(message, None));
        if index == self.slots.len() {
            self.slots.push_back(slot);
        } else {
            self.slots.insert(index, slot);
        }
        Change::Inserted(index)
    }

    /// A message held here as it is after an edit.
    pub fn update(
        &mut self,
        message: Message,
        build: impl FnOnce(Message, Option<&mut T>) -> T,
    ) -> Option<Change> {
        if !self.known.contains(&message.id) {
            return None;
        }
        let index = self.find(&message.id)?;
        self.replace(index, message, build);
        Some(Change::Replaced(index))
    }

    pub fn remove(&mut self, id: &MessageId) -> Option<Change> {
        if !self.known.remove(id) {
            return None;
        }
        let index = self.find(id)?;
        self.slots.remove(index);
        Some(Change::Removed(index))
    }

    /// A send by `author`, at the end; `error` when it already failed.
    pub fn push_pending(&mut self, author: UserId, nonce: Nonce, error: Option<Arc<str>>, item: T) {
        self.pending += 1;
        let delivery = match error {
            Some(error) => Delivery::Failed { nonce, error },
            None => Delivery::Sending(nonce),
        };
        self.slots.push_back(Slot {
            delivery,
            author,
            item,
        });
    }

    /// The send `nonce` was created as `message`.
    pub fn confirm(
        &mut self,
        nonce: &Nonce,
        message: Message,
        build: impl FnOnce(Message, Option<&mut T>) -> T,
    ) -> Option<Change> {
        Some(self.settle(self.position(nonce)?, message, build))
    }

    pub fn remove_pending(&mut self, nonce: &Nonce) -> Option<Change> {
        let index = self.position(nonce)?;
        self.pending = self.pending.saturating_sub(1);
        self.slots.remove(index);
        Some(Change::Removed(index))
    }

    pub fn fail(&mut self, nonce: &Nonce, error: Arc<str>) -> Option<Change> {
        let index = self.position(nonce)?;
        self.slots[index].delivery = Delivery::Failed {
            nonce: nonce.clone(),
            error,
        };
        Some(Change::Replaced(index))
    }

    pub fn retry(&mut self, nonce: &Nonce) -> Option<Change> {
        let index = self.position(nonce)?;
        self.slots[index].delivery = Delivery::Sending(nonce.clone());
        Some(Change::Replaced(index))
    }

    fn settle(
        &mut self,
        index: usize,
        message: Message,
        build: impl FnOnce(Message, Option<&mut T>) -> T,
    ) -> Change {
        self.pending = self.pending.saturating_sub(1);
        if self.known.contains(&message.id) {
            self.slots.remove(index);
            return Change::Removed(index);
        }
        self.known.insert(message.id);
        self.replace(index, message, build);
        Change::Replaced(index)
    }

    fn replace(
        &mut self,
        index: usize,
        message: Message,
        build: impl FnOnce(Message, Option<&mut T>) -> T,
    ) {
        let slot = &mut self.slots[index];
        slot.delivery = Delivery::Sent(message.id);
        slot.author = message.author.id;
        slot.item = build(message, Some(&mut slot.item));
    }

    fn sent(message: Message, build: impl FnOnce(Message) -> T) -> Slot<T> {
        Slot {
            delivery: Delivery::Sent(message.id),
            author: message.author.id,
            item: build(message),
        }
    }

    /// [`Self::find`], skipping the walk for ids this log never held.
    fn find_known(&self, id: &MessageId) -> Option<usize> {
        self.known.contains(id).then(|| self.find(id)).flatten()
    }

    fn find(&self, id: &MessageId) -> Option<usize> {
        self.slots
            .iter()
            .rposition(|slot| slot.delivery.id() == Some(id))
    }

    fn position(&self, nonce: &Nonce) -> Option<usize> {
        self.slots
            .iter()
            .rposition(|slot| slot.delivery.nonce() == Some(nonce))
    }
}
