use std::collections::HashSet;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

use gpui_kit::SharedString;
use jiff::tz::TimeZone;
use jiff::{SignedDuration, Timestamp};

use crate::api::{self, Media, MessageId, MessageKind, User, UserId};
use crate::components::user_avatar::AvatarSource;

/// Consecutive messages from one author closer together than this share a
/// header.
const GROUP_WINDOW: SignedDuration = SignedDuration::from_mins(7);

/// A channel's messages, oldest first, with this client's unconfirmed sends
/// at the end. Every display string is built once here so rendering a row
/// only clones reference-counted strings.
#[derive(Default)]
pub struct Timeline {
    entries: Vec<Entry>,
}

pub struct Entry {
    pub author: Author,
    pub body: Body,
    pub sent_at: Timestamp,
    pub time_label: SharedString,
    pub delivery: Delivery,
}

#[derive(Clone)]
pub struct Author {
    pub id: UserId,
    pub name: SharedString,
    pub avatar: Option<AvatarSource>,
}

#[derive(Clone)]
pub enum Body {
    Text(SharedString),
    /// Something lemon describes instead of showing: joins, attachments,
    /// message types it doesn't render yet.
    Notice(SharedString),
}

/// How a live event moved the rows, so the list can follow.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Change {
    Inserted(usize),
    Replaced(usize),
    Removed(usize),
}

pub enum Delivery {
    Sent(MessageId),
    Sending(Nonce),
    Failed { nonce: Nonce, error: SharedString },
}

/// Ties a send to the message the server creates for it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Nonce(Arc<str>);

impl Nonce {
    fn generate() -> Self {
        static COUNTER: AtomicU64 = AtomicU64::new(0);
        let count = COUNTER.fetch_add(1, Ordering::Relaxed);
        let micros = Timestamp::now().as_microsecond();
        Self(format!("{micros}{count}").into())
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl Author {
    pub fn new(user: &User, media: &Media) -> Self {
        Self {
            id: user.id.clone(),
            name: user.display_name().to_owned().into(),
            avatar: media.avatar(user).map(Into::into),
        }
    }
}

impl Entry {
    fn new(message: api::Message, media: &Media) -> Self {
        let author = Author::new(&message.author, media);
        let body = match (message.kind, message.content.is_empty()) {
            (MessageKind::UserJoin, _) => Body::Notice(format!("{} joined.", author.name).into()),
            (_, false) => Body::Text(message.content.into()),
            (_, true) if !message.attachments.is_empty() => {
                Body::Notice("Sent an attachment lemon can't show yet.".into())
            }
            (_, true) => Body::Notice("Sent a message lemon can't show yet.".into()),
        };
        Self {
            author,
            body,
            sent_at: message.timestamp,
            time_label: time_label(message.timestamp),
            delivery: Delivery::Sent(message.id),
        }
    }

    fn pending(author: Author, content: SharedString, nonce: Nonce) -> Self {
        let now = Timestamp::now();
        Self {
            author,
            body: Body::Text(content),
            sent_at: now,
            time_label: time_label(now),
            delivery: Delivery::Sending(nonce),
        }
    }

    fn id(&self) -> Option<&MessageId> {
        match &self.delivery {
            Delivery::Sent(id) => Some(id),
            _ => None,
        }
    }

    fn nonce(&self) -> Option<&Nonce> {
        match &self.delivery {
            Delivery::Sent(_) => None,
            Delivery::Sending(nonce) | Delivery::Failed { nonce, .. } => Some(nonce),
        }
    }
}

impl Timeline {
    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    pub fn get(&self, index: usize) -> Option<&Entry> {
        self.entries.get(index)
    }

    /// Where the next older page starts.
    pub fn oldest_id(&self) -> Option<&MessageId> {
        self.entries.iter().find_map(Entry::id)
    }

    /// Insert an older page, given oldest first, and return how many rows it
    /// added. Messages that already arrived live are skipped.
    pub fn prepend(&mut self, page: Vec<api::Message>, media: &Media) -> usize {
        let known: HashSet<&MessageId> = self.entries.iter().filter_map(Entry::id).collect();
        let page: Vec<Entry> = page
            .into_iter()
            .filter(|message| !known.contains(&message.id))
            .map(|message| Entry::new(message, media))
            .collect();
        let count = page.len();
        self.entries.splice(0..0, page);
        count
    }

    /// A message that just arrived live. It settles our own pending send when
    /// the nonce matches, and otherwise goes after every sent message but
    /// before the pending ones.
    pub fn receive(&mut self, message: api::Message, media: &Media) -> Change {
        let known = message
            .nonce
            .as_deref()
            .and_then(|nonce| {
                self.entries
                    .iter()
                    .rposition(|entry| entry.nonce().is_some_and(|own| own.as_str() == nonce))
            })
            .or_else(|| self.find(&message.id));
        if let Some(index) = known {
            self.entries[index] = Entry::new(message, media);
            return Change::Replaced(index);
        }
        let index = self
            .entries
            .iter()
            .rposition(|entry| entry.id().is_some())
            .map_or(0, |last_sent| last_sent + 1);
        self.entries.insert(index, Entry::new(message, media));
        Change::Inserted(index)
    }

    /// An edit. Messages not loaded yet are ignored.
    pub fn update(&mut self, message: api::Message, media: &Media) -> Option<Change> {
        let index = self.find(&message.id)?;
        self.entries[index] = Entry::new(message, media);
        Some(Change::Replaced(index))
    }

    pub fn remove(&mut self, id: &MessageId) -> Option<Change> {
        let index = self.find(id)?;
        self.entries.remove(index);
        Some(Change::Removed(index))
    }

    pub fn push_pending(&mut self, author: Author, content: SharedString) -> Nonce {
        let nonce = Nonce::generate();
        self.entries
            .push(Entry::pending(author, content, nonce.clone()));
        nonce
    }

    /// The oldest send still waiting for the server, so sends go out in the
    /// order they were written.
    pub fn next_to_send(&self) -> Option<(Nonce, SharedString)> {
        self.entries
            .iter()
            .find_map(|entry| match (&entry.delivery, &entry.body) {
                (Delivery::Sending(nonce), Body::Text(content)) => {
                    Some((nonce.clone(), content.clone()))
                }
                _ => None,
            })
    }

    /// Replace the pending send with the server's copy and return its row.
    pub fn confirm(
        &mut self,
        nonce: &Nonce,
        message: api::Message,
        media: &Media,
    ) -> Option<usize> {
        let index = self.position(nonce)?;
        self.entries[index] = Entry::new(message, media);
        Some(index)
    }

    pub fn fail(&mut self, nonce: &Nonce, error: SharedString) -> Option<usize> {
        let index = self.position(nonce)?;
        self.entries[index].delivery = Delivery::Failed {
            nonce: nonce.clone(),
            error,
        };
        Some(index)
    }

    pub fn retry(&mut self, nonce: &Nonce) -> Option<usize> {
        let index = self.position(nonce)?;
        self.entries[index].delivery = Delivery::Sending(nonce.clone());
        Some(index)
    }

    /// Whether the row at `index` continues the previous row's group and so
    /// goes without its own header.
    pub fn continues_group(&self, index: usize) -> bool {
        let Some(previous) = index.checked_sub(1).and_then(|i| self.entries.get(i)) else {
            return false;
        };
        let Some(entry) = self.entries.get(index) else {
            return false;
        };
        matches!(previous.body, Body::Text(_))
            && matches!(entry.body, Body::Text(_))
            && previous.author.id == entry.author.id
            && entry.sent_at.duration_since(previous.sent_at) < GROUP_WINDOW
    }

    /// Live events are almost always about recent messages, so search from
    /// the end.
    fn find(&self, id: &MessageId) -> Option<usize> {
        self.entries
            .iter()
            .rposition(|entry| entry.id() == Some(id))
    }

    fn position(&self, nonce: &Nonce) -> Option<usize> {
        self.entries
            .iter()
            .rposition(|entry| entry.nonce() == Some(nonce))
    }
}

fn time_label(timestamp: Timestamp) -> SharedString {
    let tz = TimeZone::system();
    let local = timestamp.to_zoned_datetime(tz.clone());
    let today = Timestamp::now().to_zoned_datetime(tz).date();
    let format = if local.date() == today {
        "Today at %H:%M"
    } else {
        "%Y-%m-%d %H:%M"
    };
    local.strftime(format).to_string().into()
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    fn message(id: &str, author: &str, at: &str, content: &str) -> api::Message {
        serde_json::from_value(json!({
            "id": id, "channel_id": "5", "type": 0, "content": content, "timestamp": at,
            "author": {"id": author, "username": format!("user{author}")},
        }))
        .expect("message")
    }

    fn media() -> Media {
        Media::new("https://media.test/")
    }

    fn me() -> Author {
        Author {
            id: serde_json::from_value(json!("1")).expect("user id"),
            name: "me".into(),
            avatar: None,
        }
    }

    fn texts(timeline: &Timeline) -> Vec<String> {
        (0..timeline.entries.len())
            .map(|index| match &timeline.get(index).expect("entry").body {
                Body::Text(text) | Body::Notice(text) => text.to_string(),
            })
            .collect()
    }

    #[test]
    fn older_pages_go_before_newer_ones() {
        let mut timeline = Timeline::default();
        timeline.prepend(
            vec![message("3", "1", "2026-01-01T10:02:00Z", "c")],
            &media(),
        );
        let added = timeline.prepend(
            vec![
                message("1", "1", "2026-01-01T10:00:00Z", "a"),
                message("2", "1", "2026-01-01T10:01:00Z", "b"),
            ],
            &media(),
        );

        assert_eq!(added, 2);
        assert_eq!(texts(&timeline), ["a", "b", "c"]);
        assert_eq!(timeline.oldest_id().map(MessageId::as_str), Some("1"));
    }

    #[test]
    fn groups_one_authors_messages_within_the_window() {
        let mut timeline = Timeline::default();
        timeline.prepend(
            vec![
                message("1", "1", "2026-01-01T10:00:00Z", "hello"),
                message("2", "1", "2026-01-01T10:05:00Z", "still me"),
                message("3", "2", "2026-01-01T10:06:00Z", "someone else"),
                message("4", "2", "2026-01-01T10:20:00Z", "much later"),
            ],
            &media(),
        );

        let grouped: Vec<bool> = (0..4).map(|i| timeline.continues_group(i)).collect();
        assert_eq!(grouped, [false, true, false, false]);
    }

    #[test]
    fn sends_go_out_in_order_and_confirm_in_place() {
        let mut timeline = Timeline::default();
        let first = timeline.push_pending(me(), "one".into());
        let second = timeline.push_pending(me(), "two".into());
        assert_eq!(timeline.next_to_send(), Some((first.clone(), "one".into())));

        let index = timeline.confirm(
            &first,
            message("9", "1", "2026-01-01T10:00:00Z", "one"),
            &media(),
        );

        assert_eq!(index, Some(0));
        assert!(matches!(
            timeline.get(0).unwrap().delivery,
            Delivery::Sent(_)
        ));
        assert_eq!(timeline.next_to_send(), Some((second, "two".into())));
    }

    #[test]
    fn a_failed_send_waits_for_a_retry() {
        let mut timeline = Timeline::default();
        let nonce = timeline.push_pending(me(), "hi".into());

        timeline.fail(&nonce, "offline".into());
        assert_eq!(timeline.next_to_send(), None);

        timeline.retry(&nonce);
        assert_eq!(timeline.next_to_send(), Some((nonce, "hi".into())));
    }

    #[test]
    fn describes_messages_it_cannot_show() {
        let mut join = message("1", "2", "2026-01-01T10:00:00Z", "");
        join.kind = MessageKind::UserJoin;
        let mut timeline = Timeline::default();
        timeline.prepend(vec![join], &media());

        assert_eq!(texts(&timeline), ["user2 joined."]);
    }

    #[test]
    fn live_messages_land_before_pending_sends() {
        let mut timeline = Timeline::default();
        timeline.prepend(
            vec![message("1", "2", "2026-01-01T10:00:00Z", "old")],
            &media(),
        );
        timeline.push_pending(me(), "mine".into());

        let change = timeline.receive(message("2", "2", "2026-01-01T10:01:00Z", "new"), &media());

        assert_eq!(change, Change::Inserted(1));
        assert_eq!(texts(&timeline), ["old", "new", "mine"]);
    }

    #[test]
    fn our_echo_settles_the_pending_send_once() {
        let mut timeline = Timeline::default();
        let nonce = timeline.push_pending(me(), "hi".into());
        let mut echo = message("9", "1", "2026-01-01T10:00:00Z", "hi");
        echo.nonce = Some(nonce.as_str().to_owned());

        assert_eq!(
            timeline.receive(echo.clone(), &media()),
            Change::Replaced(0)
        );
        // The send's own response comes back after the echo.
        assert_eq!(timeline.confirm(&nonce, echo.clone(), &media()), None);
        assert_eq!(timeline.receive(echo, &media()), Change::Replaced(0));
        assert_eq!(texts(&timeline), ["hi"]);
        assert_eq!(timeline.next_to_send(), None);
    }

    #[test]
    fn history_skips_messages_that_arrived_live() {
        let mut timeline = Timeline::default();
        timeline.receive(message("2", "2", "2026-01-01T10:01:00Z", "b"), &media());

        let added = timeline.prepend(
            vec![
                message("1", "2", "2026-01-01T10:00:00Z", "a"),
                message("2", "2", "2026-01-01T10:01:00Z", "b"),
            ],
            &media(),
        );

        assert_eq!(added, 1);
        assert_eq!(texts(&timeline), ["a", "b"]);
    }

    #[test]
    fn edits_and_deletes_apply_to_loaded_messages_only() {
        let mut timeline = Timeline::default();
        timeline.prepend(
            vec![
                message("1", "2", "2026-01-01T10:00:00Z", "a"),
                message("2", "2", "2026-01-01T10:01:00Z", "b"),
            ],
            &media(),
        );

        let edit = message("2", "2", "2026-01-01T10:01:00Z", "b, edited");
        assert_eq!(timeline.update(edit, &media()), Some(Change::Replaced(1)));
        let unseen = message("0", "2", "2025-01-01T10:00:00Z", "ancient");
        assert_eq!(timeline.update(unseen.clone(), &media()), None);
        assert_eq!(timeline.remove(&unseen.id), None);
        assert_eq!(
            timeline.remove(&message("1", "2", "2026-01-01T10:00:00Z", "").id),
            Some(Change::Removed(0))
        );

        assert_eq!(texts(&timeline), ["b, edited"]);
    }

    #[test]
    fn only_animated_avatars_get_an_animated_url() {
        let avatar = |hash: Option<&str>| {
            let user: User =
                serde_json::from_value(json!({"id": "7", "username": "kit", "avatar": hash}))
                    .expect("user");
            Author::new(&user, &media()).avatar.map(|source| {
                (
                    source.still.to_string(),
                    source.animated.map(|url| url.to_string()),
                )
            })
        };
        let base = "https://media.test/avatars/7";
        assert_eq!(
            avatar(Some("a_2f1c")),
            Some((
                format!("{base}/a_2f1c.webp?size=80&animated=false"),
                Some(format!("{base}/a_2f1c.gif?size=80")),
            )),
        );
        assert_eq!(
            avatar(Some("2f1c")),
            Some((format!("{base}/2f1c.webp?size=80&animated=false"), None)),
        );
        assert_eq!(avatar(None), None);
    }
}
