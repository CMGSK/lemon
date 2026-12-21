//! A channel's messages as the reader sees them: what was sent, in order,
//! followed by what this client is still sending.

use std::collections::{HashSet, VecDeque};
use std::ops::Range;
use std::sync::Arc;

use fluxer_model::{Message, MessageId, UserId};
use jiff::Timestamp;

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
    /// Taken out at `from`, then put in at `to` of what was left.
    Moved {
        from: usize,
        to: usize,
    },
}

/// One message, and what the view made of it.
pub struct Slot<T> {
    pub delivery: Delivery,
    author: UserId,
    /// The version shown, so an older one never replaces it.
    edited: Option<Timestamp>,
    pub item: T,
}

/// Deleted ids remembered, so a page or event that raced the delete can't
/// bring the message back.
const DELETED: usize = 256;

/// A channel's messages, each carrying the view's `T`: the sent ones by id,
/// oldest first, then this client's sends in the order they were made.
///
/// Operations that take a message also take `build`, which makes its `T`,
/// and get the `T` it replaces when there is one.
pub struct MessageLog<T> {
    slots: VecDeque<Slot<T>>,
    /// How many slots at the end are sends.
    pending: usize,
    deleted: VecDeque<MessageId>,
}

impl<T> Default for MessageLog<T> {
    fn default() -> Self {
        Self {
            slots: VecDeque::new(),
            pending: 0,
            deleted: VecDeque::new(),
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
        let index = self.find(id)?;
        Some((index, &mut self.slots[index].item))
    }

    pub fn item(&self, id: &MessageId) -> Option<&T> {
        Some(&self.slots[self.find(id)?].item)
    }

    pub fn oldest_id(&self) -> Option<MessageId> {
        self.slots.front()?.delivery.id().copied()
    }

    pub fn newest_id(&self) -> Option<MessageId> {
        let last = self.sent().checked_sub(1)?;
        self.slots[last].delivery.id().copied()
    }

    /// Discards a contiguous range of sent messages at one edge, until at
    /// most `limit` sent ones are left. A send or failed draft stays.
    pub fn trim(&mut self, limit: usize, from_front: bool) -> Range<usize> {
        let excess = self.sent().saturating_sub(limit);
        let range = if from_front {
            0..excess
        } else {
            // Keep the live tail connected until pending sends settle.
            if self.pending != 0 {
                return 0..0;
            }
            self.len() - excess..self.len()
        };
        self.slots.drain(range.clone());
        range
    }

    /// Adds `page`, history older than any message held, at the front,
    /// returning how many of its messages it added. A message in `page` no
    /// older than those held is left out: it belongs to what is already
    /// here, which a live event or a catch-up keeps whole.
    pub fn prepend(&mut self, page: Vec<Message>, mut build: impl FnMut(Message) -> T) -> usize {
        let oldest = self.oldest_id();
        let mut fresh: Vec<Message> = page
            .into_iter()
            .filter(|message| oldest.is_none_or(|oldest| message.id < oldest))
            .filter(|message| !self.deleted.contains(&message.id))
            .collect();
        fresh.sort_by_key(|message| message.id);
        fresh.dedup_by_key(|message| message.id);
        let count = fresh.len();
        self.slots.reserve(count);
        for message in fresh.into_iter().rev() {
            self.slots.push_front(Self::slot(message, &mut build));
        }
        count
    }

    /// Brings the latest messages in line with `page`, the newest ones
    /// when it was fetched, for when live events may have been missed.
    /// `whole` says `page` is the channel's entire history, and `shows`
    /// whether an item already shows a message as it is now.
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
        let oldest = page.iter().map(|message| message.id).min();
        let overlap = match oldest {
            _ if whole => 0,
            Some(oldest) => self.find(&oldest)?,
            None => return None,
        };
        // Anything newer arrived after the fetch.
        let newest = page.iter().map(|message| message.id).max();
        let current: HashSet<&MessageId> = page.iter().map(|message| &message.id).collect();
        let mut changes = Vec::new();
        // Back to front, so each index still holds when the change is applied.
        for index in (overlap..self.sent()).rev() {
            let id = self.slots[index].delivery.id().expect("sent");
            if !current.contains(id) && newest.is_none_or(|newest| *id <= newest) {
                self.slots.remove(index);
                changes.push(Change::Removed(index));
            }
        }
        for message in page {
            let change = match self.find(&message.id) {
                Some(index) if shows(&self.slots[index].item, message) => continue,
                Some(_) => self.update(message.clone(), &mut build),
                None => self.receive(message.clone(), &mut build),
            };
            changes.extend(change);
        }
        Some(changes)
    }

    /// Starts over from `page`, keeping only what is still being sent.
    pub fn restart(&mut self, page: Vec<Message>, build: impl FnMut(Message) -> T) {
        self.slots.drain(..self.sent());
        self.prepend(page, build);
    }

    /// A message that was just created, which may be the echo of a send.
    /// `None` when it changes nothing: it was deleted, or a newer version
    /// of it is shown.
    pub fn receive(
        &mut self,
        message: Message,
        build: impl FnOnce(Message, Option<&mut T>) -> T,
    ) -> Option<Change> {
        if self.deleted.contains(&message.id) {
            return None;
        }
        if let Some(nonce) = message.nonce.as_deref()
            && let Some(index) = self.position_where(|slot, own| {
                slot.author == message.author.id && own.as_str() == nonce
            })
        {
            return Some(self.settle(index, message, build));
        }
        if let Some(index) = self.find(&message.id) {
            return self
                .replace(index, message, build)
                .then_some(Change::Replaced(index));
        }
        let index = self.insertion(&message.id);
        self.slots
            .insert(index, Self::slot(message, |message| build(message, None)));
        Some(Change::Inserted(index))
    }

    /// A message held here as it is after an edit.
    pub fn update(
        &mut self,
        message: Message,
        build: impl FnOnce(Message, Option<&mut T>) -> T,
    ) -> Option<Change> {
        let index = self.find(&message.id)?;
        self.replace(index, message, build)
            .then_some(Change::Replaced(index))
    }

    /// Message `id` was deleted, whether or not it is here yet.
    pub fn remove(&mut self, id: &MessageId) -> Option<Change> {
        if !self.deleted.contains(id) {
            if self.deleted.len() == DELETED {
                self.deleted.pop_front();
            }
            self.deleted.push_back(*id);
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
            edited: None,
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
        let index = self.position(nonce)?;
        Some(self.settle(index, message, build))
    }

    pub fn remove_pending(&mut self, nonce: &Nonce) -> Option<Change> {
        let index = self.position(nonce)?;
        self.pending -= 1;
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

    /// How many slots at the front are sent messages.
    fn sent(&self) -> usize {
        self.slots.len() - self.pending
    }

    /// Turns the send at `index` into `message`, which joins the sent ones
    /// in id order; it goes when that message is already here or deleted.
    fn settle(
        &mut self,
        index: usize,
        message: Message,
        build: impl FnOnce(Message, Option<&mut T>) -> T,
    ) -> Change {
        let mut send = self.slots.remove(index).expect("sends are held");
        self.pending -= 1;
        if self.deleted.contains(&message.id) || self.find(&message.id).is_some() {
            return Change::Removed(index);
        }
        let to = self.insertion(&message.id);
        let slot = Self::slot(message, |message| build(message, Some(&mut send.item)));
        self.slots.insert(to, slot);
        if to == index {
            Change::Replaced(index)
        } else {
            Change::Moved { from: index, to }
        }
    }

    /// Shows `message` at `index` unless what is shown is newer.
    fn replace(
        &mut self,
        index: usize,
        message: Message,
        build: impl FnOnce(Message, Option<&mut T>) -> T,
    ) -> bool {
        let slot = &mut self.slots[index];
        if message.edited_timestamp < slot.edited {
            return false;
        }
        slot.edited = message.edited_timestamp;
        slot.item = build(message, Some(&mut slot.item));
        true
    }

    fn slot(message: Message, build: impl FnOnce(Message) -> T) -> Slot<T> {
        Slot {
            delivery: Delivery::Sent(message.id),
            author: message.author.id,
            edited: message.edited_timestamp,
            item: build(message),
        }
    }

    /// Where sent message `id` is, or would go.
    fn insertion(&self, id: &MessageId) -> usize {
        self.slots
            .partition_point(|slot| slot.delivery.id().is_some_and(|sent| sent < id))
    }

    fn find(&self, id: &MessageId) -> Option<usize> {
        let index = self.insertion(id);
        (self.slots.get(index)?.delivery.id() == Some(id)).then_some(index)
    }

    fn position(&self, nonce: &Nonce) -> Option<usize> {
        self.position_where(|_, own| own == nonce)
    }

    /// The newest send that `matches`.
    fn position_where(&self, matches: impl Fn(&Slot<T>, &Nonce) -> bool) -> Option<usize> {
        let sent = self.sent();
        let offset = self.slots.range(sent..).rposition(|slot| {
            slot.delivery
                .nonce()
                .is_some_and(|nonce| matches(slot, nonce))
        })?;
        Some(sent + offset)
    }
}
