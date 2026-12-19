use std::cell::RefCell;
use std::collections::{HashSet, VecDeque};
use std::sync::Arc;
use std::time::{Duration, Instant};

use gpui_kit::SharedString;
use jiff::civil::Date;
use jiff::tz::TimeZone;
use jiff::{SignedDuration, Timestamp, ZonedDateTime};

use super::clip::{Clip, Playback};
use super::content::content;
use super::embed::{self, EmbedView};
use super::mention::Names;
use super::mention_target::MentionTarget;
use super::picture::{Frame, Picture, Source};
use super::reactions::Reactions;
use super::send_queue::{Nonce, Pending};
use crate::api::{self, Media, MessageId, MessageKind, ReplyTo, User, UserId};
use crate::components::presence::Presence;
use crate::components::user_avatar::AvatarSource;
use crate::guild_roles::Roles;
use crate::markup::document::Block;
use crate::markup::{Document, Rich, Span, SpanKind};

const GROUP_WINDOW: SignedDuration = SignedDuration::from_mins(7);
const ATTACHMENT: Frame = Frame::Fit(400, 300);

#[derive(Default)]
pub struct Timeline {
    entries: VecDeque<Entry>,
    /// O(1) membership index for sent message IDs so `prepend` and `receive`
    /// never rebuild a HashSet or scan the full timeline for new messages.
    known_ids: HashSet<MessageId>,
    /// Number of unsent/failed pending entries in `entries`, so `receive`
    /// skips O(N) nonce & tail scans when 0.
    pending_count: usize,
    roles: Arc<Roles>,
}

pub struct Entry {
    pub author: Author,
    author_username: SharedString,
    /// A webhook has no profile.
    pub by_webhook: bool,
    /// What it answers, shown above it.
    pub reply: Option<Reply>,
    /// `None` only when there are attachments or embeds to show instead.
    pub body: Option<Body>,
    /// Original text, including markup and links that may be replaced by an embed.
    pub source_text: SharedString,
    pub attachments: Arc<[Attachment]>,
    pub embeds: Arc<[EmbedView]>,
    pub mentions: Vec<UserId>,
    pub mentions_everyone: bool,
    pub sent_at: Timestamp,
    /// The local day it was sent, which the day dividers go by.
    pub day: Date,
    /// The local time of day, "14:02": the divider above names the day.
    pub clock: SharedString,
    /// Precomputed "DD/MM/YYYY HH:MM" fallback stamp so older rows allocate
    /// nothing on render.
    date_stamp: SharedString,
    /// Precomputed reading order for text selection across messages.
    pub order: u64,
    /// Precomputed element/hover group id (`"message-{id}"` / `"pending-message-{nonce}"`).
    pub group: SharedString,
    pub delivery: Delivery,
    /// Precomputed on construction so rendering visible rows doesn't re-walk
    /// attachments and embeds every frame.
    animates: bool,
    pub reactions: Reactions,
    /// Kept to relabel role mentions once the roles load.
    mentions_roles: Option<Box<api::Message>>,
}

#[derive(Clone)]
pub struct Author {
    pub id: UserId,
    pub name: SharedString,
    pub avatar: Option<AvatarSource>,
}

/// The message a reply answers.
#[derive(Clone)]
pub struct Reply {
    pub id: MessageId,
    pub original: Original,
    /// Whether the reply pinged its author.
    pub pinged: bool,
    /// Kept to relabel role mentions in the quote once the roles load.
    mentions_roles: Option<Box<api::Message>>,
}

#[derive(Clone)]
pub enum Original {
    Shown(Quote),
    Deleted,
    /// The server left it out.
    Unknown,
}

/// A message as a reply shows it, on one line.
#[derive(Clone)]
pub struct Quote {
    pub author: Author,
    pub by_webhook: bool,
    /// `None` when it has only attachments or embeds.
    pub text: Option<Rich>,
}

#[derive(Clone)]
pub enum Body {
    Text(Document),
    Notice(SharedString),
}

#[derive(Clone)]
pub enum Attachment {
    Image(Picture),
    Clip(Clip),
    File {
        name: SharedString,
        size: SharedString,
        url: Option<SharedString>,
    },
}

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

impl Author {
    pub fn new(user: &User, media: &Media) -> Self {
        Self {
            id: user.id.clone(),
            name: user.display_name().to_owned().into(),
            avatar: media.avatar(user).map(Into::into),
        }
    }
}

impl Reply {
    fn of(message: &api::Message, media: &Media, roles: &Roles) -> Option<Self> {
        let reference = message.message_reference.as_ref()?;
        if message.kind != MessageKind::Reply {
            return None;
        }
        let (original, mentions_roles) = match &message.referenced_message {
            Some(Some(original)) => (
                Original::Shown(Quote::of(original, media, roles)),
                original.content.contains("<@&").then(|| original.clone()),
            ),
            Some(None) => (Original::Deleted, None),
            None => (Original::Unknown, None),
        };
        let pinged = match &original {
            Original::Shown(quote) => message
                .mentions
                .iter()
                .any(|user| user.id == quote.author.id),
            Original::Deleted | Original::Unknown => false,
        };
        Some(Self {
            id: reference.message_id.clone(),
            original,
            pinged,
            mentions_roles,
        })
    }
}

impl Quote {
    fn of(message: &api::Message, media: &Media, roles: &Roles) -> Self {
        let text = (!message.content.is_empty()).then(|| {
            let document = content(&message.content, &Names::sent(message), roles);
            one_line(&document.blocks)
        });
        Self {
            author: Author::new(&message.author, media),
            by_webhook: message.webhook_id.is_some(),
            text,
        }
    }
}

/// Blocks run together on one line, as a reply quotes them. Links stay as
/// text, so a click on the quote always jumps to the message.
fn one_line(blocks: &[Block]) -> Rich {
    let mut line = Line::default();
    line.blocks(blocks);
    let text = line.text.replace(['\n', '\r'], " ");
    line.spans
        .sort_by_key(|span| (span.range.start, std::cmp::Reverse(span.range.end)));
    Rich {
        text: text.into(),
        spans: line.spans.into(),
    }
}

#[derive(Default)]
struct Line {
    text: String,
    spans: Vec<Span>,
}

impl Line {
    fn blocks(&mut self, blocks: &[Block]) {
        for block in blocks {
            match block {
                Block::Paragraph(rich) | Block::Heading(_, rich) | Block::Subtext(rich) => {
                    self.rich(rich)
                }
                Block::Quote(blocks) | Block::Alert(_, blocks) => self.blocks(blocks),
                Block::List(items) => items.iter().for_each(|item| self.blocks(&item.blocks)),
                Block::Code { text, .. } => {
                    let start = self.space();
                    self.text.push_str(text);
                    self.span(start, SpanKind::Code);
                }
                Block::Spoiler(index, blocks) => {
                    let start = self.space();
                    self.blocks(blocks);
                    let index = *index;
                    self.span(
                        start,
                        SpanKind::Spoiler {
                            index,
                            shown: false,
                        },
                    );
                }
                Block::Table { header, rows, .. } => header
                    .iter()
                    .chain(rows.iter().flatten())
                    .for_each(|cell| self.rich(cell)),
                Block::Gap(_) => {}
            }
        }
    }

    fn rich(&mut self, rich: &Rich) {
        let start = self.space();
        self.text.push_str(&rich.text);
        let spans = rich
            .spans
            .iter()
            .filter(|span| !matches!(span.kind, SpanKind::Link(_)));
        self.spans.extend(spans.map(|span| Span {
            range: span.range.start + start..span.range.end + start,
            kind: span.kind.clone(),
        }));
    }

    /// Where the next block starts, a space after the last.
    fn space(&mut self) -> usize {
        if !self.text.is_empty() && !self.text.ends_with(' ') {
            self.text.push(' ');
        }
        self.text.len()
    }

    fn span(&mut self, start: usize, kind: SpanKind) {
        if start < self.text.len() {
            self.spans.push(Span {
                range: start..self.text.len(),
                kind,
            });
        }
    }
}

impl Entry {
    /// Whether this already shows `message` as it is now, so redrawing it
    /// would change nothing.
    fn shows(&self, message: &api::Message) -> bool {
        *self.source_text == message.content
            && self.attachments.len() == message.attachments.len()
            && self.embeds.len() == embed::view_count(&message.embeds)
            && self.reactions.matches(&message.reactions)
    }

    /// Timestamp shown in a group header: "Today at 14:02", "Yesterday at 14:02",
    /// or the precomputed "15/12/2026 14:02" without formatting on every render.
    pub fn header_stamp(&self) -> SharedString {
        match nearby(self.day) {
            Some(name) => format!("{name} at {}", self.clock).into(),
            None => self.date_stamp.clone(),
        }
    }

    fn new(mut message: api::Message, media: &Media, roles: &Roles) -> Self {
        let reactions = Reactions::new(std::mem::take(&mut message.reactions));
        let author = Author::new(&message.author, media);
        let reply = Reply::of(&message, media, roles);
        let mentions = message
            .mentions
            .iter()
            .map(|user| user.id.clone())
            .collect();
        let embeds: Arc<[EmbedView]> = embed::views(&message.embeds).into();
        let body = match message.kind {
            MessageKind::UserJoin => Some(Body::Notice(format!("{} joined.", author.name).into())),
            _ if embed::replaces_text(&message.content, &message.embeds) => None,
            _ if !message.content.is_empty() => Some(Body::Text(content(
                &message.content,
                &Names::sent(&message),
                roles,
            ))),
            _ if !message.attachments.is_empty() || !embeds.is_empty() => None,
            _ => Some(Body::Notice("Sent a message lemon can't show yet.".into())),
        };
        let mentions_roles = (matches!(body, Some(Body::Text(_)))
            && message.content.contains("<@&"))
        .then(|| Box::new(message.clone()));
        let attachments: Arc<[Attachment]> = message
            .attachments
            .into_iter()
            .map(Attachment::new)
            .collect();
        let animates = compute_animates(&author, &attachments, &embeds);
        let zoned = local(message.timestamp);
        let day = zoned.date();
        let clock: SharedString = zoned.strftime("%H:%M").to_string().into();
        let date_stamp: SharedString = format!("{} {clock}", day.strftime("%d/%m/%Y")).into();
        let author_username: SharedString = message.author.username.clone().into();
        let order = message.id.as_str().parse().unwrap_or(u64::MAX);
        let group: SharedString = format!("message-{}", message.id.as_str()).into();
        Self {
            author,
            author_username,
            by_webhook: message.webhook_id.is_some(),
            reply,
            body,
            source_text: message.content.into(),
            attachments,
            embeds,
            mentions,
            mentions_everyone: message.mention_everyone,
            sent_at: message.timestamp,
            day,
            clock,
            date_stamp,
            order,
            group,
            delivery: Delivery::Sent(message.id),
            animates,
            mentions_roles,
            reactions,
        }
    }

    fn pending(author: Author, send: &Pending, roles: &Roles) -> Self {
        let attachments: Arc<[Attachment]> = send
            .submission
            .uploads
            .iter()
            .map(|upload| Attachment::File {
                name: upload.filename.clone().into(),
                size: file_size(upload.size()).into(),
                url: None,
            })
            .collect();
        let text = &send.submission.text;
        let delivery = match &send.error {
            Some(error) => Delivery::Failed {
                nonce: send.nonce.clone(),
                error: error.clone(),
            },
            None => Delivery::Sending(send.nonce.clone()),
        };
        let animates = compute_animates(&author, &attachments, &[]);
        let zoned = local(send.submitted_at);
        let day = zoned.date();
        let clock: SharedString = zoned.strftime("%H:%M").to_string().into();
        let date_stamp: SharedString = format!("{} {clock}", day.strftime("%d/%m/%Y")).into();
        let group: SharedString = format!("pending-message-{}", send.nonce.as_str()).into();
        let author_username = author.name.clone();
        Self {
            author,
            author_username,
            by_webhook: false,
            reply: None,
            body: (!text.is_empty()).then(|| {
                let names = Names::drafted(&send.submission.mentioned);
                Body::Text(content(text, &names, roles))
            }),
            source_text: text.clone(),
            attachments,
            embeds: Arc::default(),
            mentions: Vec::new(),
            mentions_everyone: false,
            sent_at: send.submitted_at,
            day,
            clock,
            date_stamp,
            order: u64::MAX,
            group,
            delivery,
            animates,
            mentions_roles: None,
            reactions: Reactions::default(),
        }
    }

    pub fn mentions(&self, user: &UserId) -> bool {
        self.mentions_everyone || self.mentions.contains(user)
    }

    pub fn animates(&self) -> bool {
        self.animates
    }

    /// Mention candidate for this entry's author, or `None` for webhooks.
    pub fn mention_target(&self) -> Option<MentionTarget> {
        (!self.by_webhook).then(|| MentionTarget::User {
            id: self.author.id.clone(),
            name: self.author.name.clone(),
            username: self.author_username.clone(),
            avatar: self.author.avatar.clone(),
            presence: Presence::Offline,
        })
    }

    /// How a reply to it shows it.
    fn quote(&self) -> Quote {
        let text = match &self.body {
            Some(Body::Text(document)) => Some(one_line(&document.blocks)),
            Some(Body::Notice(notice)) => Some(Rich::plain(notice.clone())),
            // Its text became an embed, which the quote can't show.
            None if !self.source_text.is_empty() => Some(one_line(&[Block::Paragraph(
                Rich::plain(self.source_text.clone()),
            )])),
            None => None,
        };
        Quote {
            author: self.author.clone(),
            by_webhook: self.by_webhook,
            text,
        }
    }

    fn is_notice(&self) -> bool {
        matches!(self.body, Some(Body::Notice(_)))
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

    pub fn len(&self) -> usize {
        self.entries.len()
    }

    pub fn get(&self, index: usize) -> Option<&Entry> {
        self.entries.get(index)
    }

    pub fn index_of(&self, id: &MessageId) -> Option<usize> {
        self.find(id)
    }

    pub fn oldest_id(&self) -> Option<&MessageId> {
        self.entries.iter().find_map(Entry::id)
    }

    pub fn newest_id(&self) -> Option<&MessageId> {
        self.entries.iter().rev().find_map(Entry::id)
    }

    /// Discard a contiguous range of delivered messages at the edge away
    /// from the reader. A send or failed draft must stay in the timeline.
    pub fn trim(&mut self, limit: usize, from_front: bool) -> std::ops::Range<usize> {
        let excess = self.known_ids.len().saturating_sub(limit);
        let range = if from_front {
            let count = self
                .entries
                .iter()
                .take(excess)
                .take_while(|e| e.id().is_some())
                .count();
            0..count
        } else {
            // Keep the live tail connected until pending sends settle.
            if self.pending_count != 0 {
                return 0..0;
            }
            self.len() - excess..self.len()
        };
        for entry in self.entries.drain(range.clone()) {
            self.known_ids
                .remove(entry.id().expect("only sent messages are trimmed"));
        }
        range
    }

    /// Up to `limit` unique non-webhook authors in this channel, newest message
    /// first, matching Fluxer's `buildRecentSpeakerOptions`.
    pub fn recent_speakers(&self, limit: usize) -> Vec<MentionTarget> {
        let mut seen: HashSet<&UserId> = HashSet::new();
        let mut speakers = Vec::with_capacity(limit);
        for entry in self.entries.iter().rev() {
            if entry.by_webhook || !seen.insert(&entry.author.id) {
                continue;
            }
            speakers.push(MentionTarget::User {
                id: entry.author.id.clone(),
                name: entry.author.name.clone(),
                username: entry.author_username.clone(),
                avatar: entry.author.avatar.clone(),
                presence: Presence::Offline,
            });
            if speakers.len() >= limit {
                break;
            }
        }
        speakers
    }

    /// Relabels role mentions with `roles`, returning the entries it changed.
    pub fn set_roles(&mut self, roles: Arc<Roles>) -> Vec<usize> {
        self.roles = roles;
        let roles = &self.roles;
        let mut changed = Vec::new();
        for (index, entry) in self.entries.iter_mut().enumerate() {
            let mut relabeled = false;
            if let Some(message) = &entry.mentions_roles {
                entry.body = Some(Body::Text(content(
                    &message.content,
                    &Names::sent(message),
                    roles,
                )));
                relabeled = true;
            }
            if let Some(reply) = &mut entry.reply
                && let (Some(original), Original::Shown(quote)) =
                    (&reply.mentions_roles, &mut reply.original)
            {
                let document = content(&original.content, &Names::sent(original), roles);
                quote.text = Some(one_line(&document.blocks));
                relabeled = true;
            }
            if relabeled {
                changed.push(index);
            }
        }
        changed
    }

    pub fn prepend(&mut self, page: Vec<api::Message>, media: &Media) -> usize {
        let mut fresh = Vec::with_capacity(page.len());
        for message in page {
            if self.known_ids.insert(message.id.clone()) {
                fresh.push(Entry::new(message, media, &self.roles));
            }
        }
        let count = fresh.len();
        self.entries.reserve(count);
        for entry in fresh.into_iter().rev() {
            self.entries.push_front(entry);
        }
        count
    }

    /// Brings the latest messages in line with `page`, the newest ones
    /// oldest first, for when live events may have been missed. `whole`
    /// says `page` is the channel's entire history.
    ///
    /// `None` when `page` doesn't reach back to a message already here, so
    /// some may be missing in between: start again from `page` instead.
    pub fn catch_up(
        &mut self,
        page: &[api::Message],
        whole: bool,
        media: &Media,
    ) -> Option<Vec<Change>> {
        let overlap = match page.first() {
            _ if whole => 0,
            Some(oldest) => self.find(&oldest.id)?,
            None => return None,
        };
        let current: HashSet<&MessageId> = page.iter().map(|message| &message.id).collect();
        let mut changes = Vec::new();
        // Back to front, so each index still holds when the change is applied.
        for index in (overlap..self.entries.len()).rev() {
            if let Some(id) = self.entries[index].id()
                && !current.contains(id)
            {
                self.known_ids.remove(id);
                self.entries.remove(index);
                changes.push(Change::Removed(index));
            }
        }
        for message in page {
            let change = match self.find(&message.id) {
                Some(index) if self.entries[index].shows(message) => continue,
                Some(_) => self.update(message.clone(), media),
                None => Some(self.receive(message.clone(), media)),
            };
            changes.extend(change);
        }
        Some(changes)
    }

    /// Starts over from `page`, oldest first, keeping only what is still
    /// being sent.
    pub fn restart(&mut self, page: Vec<api::Message>, media: &Media) {
        self.entries.retain(|entry| entry.id().is_none());
        self.pending_count = self.entries.len();
        self.known_ids.clear();
        self.prepend(page, media);
    }

    pub fn receive(&mut self, message: api::Message, media: &Media) -> Change {
        if self.pending_count > 0
            && let Some(nonce) = message.nonce.as_deref()
            && let Some(index) = self.entries.iter().rposition(|entry| {
                entry.author.id == message.author.id
                    && entry.nonce().is_some_and(|own| own.as_str() == nonce)
            })
        {
            return self.settle(index, message, media);
        }
        if self.known_ids.contains(&message.id)
            && let Some(index) = self.find(&message.id)
        {
            self.replace(index, message, media);
            return Change::Replaced(index);
        }
        let index = if self.pending_count == 0 {
            self.entries.len()
        } else {
            self.entries
                .iter()
                .rposition(|entry| entry.id().is_some())
                .map_or(0, |last_sent| last_sent + 1)
        };
        self.known_ids.insert(message.id.clone());
        let entry = Entry::new(message, media, &self.roles);
        if index == self.entries.len() {
            self.entries.push_back(entry);
        } else {
            self.entries.insert(index, entry);
        }
        Change::Inserted(index)
    }

    pub fn update(&mut self, message: api::Message, media: &Media) -> Option<Change> {
        if !self.known_ids.contains(&message.id) {
            return None;
        }
        let index = self.find(&message.id)?;
        // An edit may leave reactions out; their own events keep them.
        let kept = message
            .reactions
            .is_empty()
            .then(|| self.entries[index].reactions.clone());
        self.replace(index, message, media);
        if let Some(kept) = kept {
            self.entries[index].reactions = kept;
        }
        Some(Change::Replaced(index))
    }

    pub fn reactions(&self, id: &MessageId) -> Option<&Reactions> {
        Some(&self.entries[self.find_known(id)?].reactions)
    }

    /// Applies `change` to the reactions of message `id`, which returns
    /// whether it changed anything.
    pub fn react(
        &mut self,
        id: &MessageId,
        change: impl FnOnce(&mut Reactions) -> bool,
    ) -> Option<Change> {
        let index = self.find_known(id)?;
        change(&mut self.entries[index].reactions).then_some(Change::Replaced(index))
    }

    /// Shows `original` in the replies to it, or that it was deleted when
    /// `None`, returning the entries it changed.
    pub fn refresh_replies(
        &mut self,
        id: &MessageId,
        original: Option<&api::Message>,
        media: &Media,
    ) -> Vec<usize> {
        let mut changed = Vec::new();
        for (index, entry) in self.entries.iter_mut().enumerate() {
            let Some(reply) = entry.reply.as_mut().filter(|reply| reply.id == *id) else {
                continue;
            };
            reply.original = match original {
                Some(original) => Original::Shown(Quote::of(original, media, &self.roles)),
                None => Original::Deleted,
            };
            reply.mentions_roles = original
                .filter(|original| original.content.contains("<@&"))
                .map(|original| Box::new(original.clone()));
            changed.push(index);
        }
        changed
    }

    pub fn remove(&mut self, id: &MessageId) -> Option<Change> {
        if !self.known_ids.remove(id) {
            return None;
        }
        let index = self.find(id)?;
        self.entries.remove(index);
        Some(Change::Removed(index))
    }

    pub fn push_pending(&mut self, author: Author, send: &Pending) {
        self.pending_count += 1;
        let mut entry = Entry::pending(author, send, &self.roles);
        entry.reply = send
            .submission
            .reply
            .as_ref()
            .map(|reply| self.reply_to(reply));
        self.entries.push_back(entry);
    }

    /// A reply being sent quotes the message as this timeline shows it.
    fn reply_to(&self, reply: &ReplyTo) -> Reply {
        let original = self
            .find(&reply.message)
            .map_or(Original::Unknown, |index| {
                Original::Shown(self.entries[index].quote())
            });
        Reply {
            id: reply.message.clone(),
            original,
            pinged: reply.mention,
            mentions_roles: None,
        }
    }

    pub fn confirm(
        &mut self,
        nonce: &Nonce,
        message: api::Message,
        media: &Media,
    ) -> Option<Change> {
        Some(self.settle(self.position(nonce)?, message, media))
    }

    fn settle(&mut self, index: usize, message: api::Message, media: &Media) -> Change {
        self.pending_count = self.pending_count.saturating_sub(1);
        if self.known_ids.contains(&message.id) {
            self.entries.remove(index);
            return Change::Removed(index);
        }
        self.known_ids.insert(message.id.clone());
        self.replace(index, message, media);
        Change::Replaced(index)
    }

    /// An edit can leave the original out, so the quote already shown stays.
    fn replace(&mut self, index: usize, message: api::Message, media: &Media) {
        let mut entry = Entry::new(message, media, &self.roles);
        let previous = &mut self.entries[index];
        if let Some(reply) = &mut entry.reply
            && matches!(reply.original, Original::Unknown)
            && let Some(known) = previous.reply.take().filter(|known| known.id == reply.id)
        {
            *reply = known;
        }
        *previous = entry;
    }

    pub fn remove_pending(&mut self, nonce: &Nonce) -> Option<Change> {
        let index = self.position(nonce)?;
        self.pending_count = self.pending_count.saturating_sub(1);
        self.entries.remove(index);
        Some(Change::Removed(index))
    }

    pub fn fail(&mut self, nonce: &Nonce, error: SharedString) -> Option<Change> {
        let index = self.position(nonce)?;
        self.entries[index].delivery = Delivery::Failed {
            nonce: nonce.clone(),
            error,
        };
        Some(Change::Replaced(index))
    }

    pub fn retry(&mut self, nonce: &Nonce) -> Option<Change> {
        let index = self.position(nonce)?;
        self.entries[index].delivery = Delivery::Sending(nonce.clone());
        Some(Change::Replaced(index))
    }

    pub fn continues_group(&self, index: usize) -> bool {
        let Some(previous) = index.checked_sub(1).and_then(|i| self.entries.get(i)) else {
            return false;
        };
        let Some(entry) = self.entries.get(index) else {
            return false;
        };
        !previous.is_notice()
            && !entry.is_notice()
            && entry.reply.is_none()
            && previous.author.id == entry.author.id
            && previous.day == entry.day
            && entry.sent_at.duration_since(previous.sent_at) < GROUP_WINDOW
    }

    /// Whether the message at `index` is the first of its day, and so gets a
    /// divider above it.
    pub fn starts_day(&self, index: usize) -> bool {
        let Some(entry) = self.entries.get(index) else {
            return false;
        };
        index
            .checked_sub(1)
            .and_then(|i| self.entries.get(i))
            .is_none_or(|previous| previous.day != entry.day)
    }

    /// [`Self::find`], skipping the walk for ids this timeline never held.
    fn find_known(&self, id: &MessageId) -> Option<usize> {
        self.known_ids.contains(id).then(|| self.find(id)).flatten()
    }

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

#[cfg(test)]
pub(crate) fn bench_prepend_pages(pages: Vec<Vec<api::Message>>, media: &Media) -> usize {
    let mut timeline = Timeline::default();
    let mut total = 0;
    for page in pages {
        total += timeline.prepend(page, media);
    }
    total
}

fn compute_animates(author: &Author, attachments: &[Attachment], embeds: &[EmbedView]) -> bool {
    author
        .avatar
        .as_ref()
        .is_some_and(|avatar| avatar.animated.is_some())
        || attachments.iter().any(|attachment| match attachment {
            Attachment::Image(picture) => picture.animated,
            Attachment::Clip(clip) => clip.mode == Playback::Loop,
            Attachment::File { .. } => false,
        })
        || embeds.iter().any(EmbedView::animates)
}

impl Attachment {
    fn new(attachment: api::Attachment) -> Self {
        let kind = attachment.content_type.as_deref().unwrap_or_default();
        let source = || Source {
            name: &attachment.filename,
            proxy_url: attachment.proxy_url.as_deref(),
            url: attachment.url.as_deref(),
            width: attachment.width,
            height: attachment.height,
            animated: kind == "image/gif",
        };
        let shown = match kind {
            _ if kind.starts_with("image/") => Picture::new(source(), ATTACHMENT).map(Self::Image),
            _ if kind.starts_with("video/") => {
                Picture::of_video(source(), ATTACHMENT).map(|still| {
                    Self::Clip(Clip {
                        url: attachment
                            .proxy_url
                            .clone()
                            .or(attachment.url.clone())
                            .unwrap_or_default()
                            .into(),
                        page: still.full.clone(),
                        still,
                        mode: Playback::Watch,
                    })
                })
            }
            _ => None,
        };
        if let Some(shown) = shown {
            return shown;
        }
        Self::File {
            name: attachment.filename.into(),
            size: file_size(attachment.size).into(),
            url: attachment.url.or(attachment.proxy_url).map(Into::into),
        }
    }
}

fn file_size(bytes: u64) -> String {
    const UNITS: [&str; 4] = ["KB", "MB", "GB", "TB"];
    if bytes < 1024 {
        return format!("{bytes} B");
    }
    let mut value = bytes as f64 / 1024.0;
    let mut unit = 0;
    while value >= 1024.0 && unit < UNITS.len() - 1 {
        value /= 1024.0;
        unit += 1;
    }
    format!("{value:.1} {}", UNITS[unit])
}

fn local(timestamp: Timestamp) -> ZonedDateTime {
    timestamp.to_zoned_datetime(TimeZone::system())
}

thread_local! {
    /// Cached local calendar date refreshed at most once per second so
    /// rendering 20–30 visible rows doesn't call `ZonedDateTime::now()` per row.
    static TODAY: RefCell<Option<(Instant, Date)>> = const { RefCell::new(None) };
}

fn today() -> Date {
    let now = Instant::now();
    TODAY.with(|slot| {
        let mut slot = slot.borrow_mut();
        if let Some((at, date)) = *slot
            && now.saturating_duration_since(at) < Duration::from_secs(1)
        {
            return date;
        }
        let date = ZonedDateTime::now().date();
        *slot = Some((now, date));
        date
    })
}

/// "Today" or "Yesterday", for days near enough to name.
fn nearby(day: Date) -> Option<&'static str> {
    let today = today();
    if day == today {
        Some("Today")
    } else if today.yesterday().is_ok_and(|yesterday| day == yesterday) {
        Some("Yesterday")
    } else {
        None
    }
}

/// A day divider's label: "Today", "Yesterday", or the date.
pub fn day_label(day: Date) -> SharedString {
    match nearby(day) {
        Some(name) => name.into(),
        None => day.strftime("%A, %B %-d, %Y").to_string().into(),
    }
}

#[cfg(test)]
/// When a message group was sent: "Today at 14:02", "Yesterday at 14:02",
/// or "15/12/2026 14:02". Worked out as the row renders, so "Today" turns
/// into "Yesterday" overnight.
pub fn stamp(day: Date, clock: &str) -> SharedString {
    match nearby(day) {
        Some(name) => format!("{name} at {clock}").into(),
        None => format!("{} {clock}", day.strftime("%d/%m/%Y")).into(),
    }
}

pub(super) fn time_label(timestamp: Timestamp) -> SharedString {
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
    use super::super::composer::Submit;
    use super::super::mention::Named;
    use super::super::mention::tests::unpadded;
    use crate::markup::{Rich, SpanKind};
    use gpui_kit::{px, size};
    use serde_json::json;

    use super::*;

    fn paragraph(document: &Document) -> &Rich {
        document.paragraph().expect("one paragraph")
    }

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

    fn pending(timeline: &mut Timeline, text: &str) -> Nonce {
        let send = Pending::new(Submit {
            text: text.to_owned().into(),
            uploads: Vec::new(),
            mentioned: Vec::new(),
            reply: None,
        });
        timeline.push_pending(me(), &send);
        send.nonce
    }

    fn texts(timeline: &Timeline) -> Vec<String> {
        (0..timeline.entries.len())
            .map(|index| match &timeline.get(index).expect("entry").body {
                Some(Body::Text(document)) => paragraph(document).text.to_string(),
                Some(Body::Notice(text)) => text.to_string(),
                None => String::new(),
            })
            .collect()
    }

    /// `id` answering `original`, which the server sent as `referenced`.
    fn reply(id: &str, original: &str, referenced: Option<serde_json::Value>) -> api::Message {
        let mut reply = json!({
            "id": id, "channel_id": "5", "type": 19, "content": "agreed",
            "timestamp": "2026-01-01T10:05:00Z", "author": {"id": "3", "username": "user3"},
            "message_reference": {"channel_id": "5", "message_id": original, "type": 0},
            "mentions": [{"id": "2", "username": "user2"}],
        });
        if let Some(referenced) = referenced {
            reply["referenced_message"] = referenced;
        }
        serde_json::from_value(reply).expect("reply")
    }

    fn quote(timeline: &Timeline, index: usize) -> Option<String> {
        let reply = timeline.get(index)?.reply.as_ref()?;
        Some(match &reply.original {
            Original::Shown(quote) => format!(
                "{}{}: {}",
                if reply.pinged { "@" } else { "" },
                quote.author.name,
                quote
                    .text
                    .as_ref()
                    .map_or("<media>", |text| text.text.as_ref()),
            ),
            Original::Deleted => "deleted".into(),
            Original::Unknown => "unknown".into(),
        })
    }

    #[test]
    fn a_reply_quotes_its_original_on_one_line_and_starts_a_group() {
        let original = message("1", "2", "2026-01-01T10:00:00Z", "see\nhttps://a.test");
        let mut timeline = Timeline::default();
        timeline.prepend(
            vec![
                original.clone(),
                reply("2", "1", Some(json!({
                    "id": "1", "channel_id": "5", "type": 0, "content": "see\nhttps://a.test",
                    "timestamp": "2026-01-01T10:00:00Z", "author": {"id": "2", "username": "user2"},
                }))),
                reply("3", "0", Some(json!(null))),
                reply("4", "0", None),
            ],
            &media(),
        );
        assert_eq!(
            quote(&timeline, 1).as_deref(),
            Some("@user2: see https://a.test")
        );
        let shown = timeline.get(1).unwrap().reply.as_ref().unwrap();
        let Original::Shown(Quote {
            text: Some(text), ..
        }) = &shown.original
        else {
            panic!("expected a quote");
        };
        assert!(text.spans.is_empty(), "links in a quote stay text");
        assert_eq!(quote(&timeline, 2).as_deref(), Some("deleted"));
        assert_eq!(quote(&timeline, 3).as_deref(), Some("unknown"));
        assert!(!timeline.continues_group(1));
        assert_eq!(timeline.index_of(&shown.id), Some(0));
    }

    #[test]
    fn a_quote_runs_every_block_onto_one_line() {
        let document = content(
            "# Title\n> quoted **bold**\n- one\n- two\n```\nlet a;\nlet b;\n```",
            &Names::drafted(&[]),
            &Roles::default(),
        );
        let line = one_line(&document.blocks);
        assert_eq!(line.text, "Title quoted bold one two let a; let b;");
        let kinds: Vec<_> = line
            .spans
            .iter()
            .map(|span| (&line.text[span.range.clone()], span.kind.clone()))
            .collect();
        assert_eq!(
            kinds,
            [("bold", SpanKind::Bold), ("let a; let b;", SpanKind::Code)]
        );
    }

    #[test]
    fn replies_follow_their_original_being_edited_or_deleted() {
        let media = media();
        let original = message("1", "2", "2026-01-01T10:00:00Z", "first");
        let mut timeline = Timeline::default();
        timeline.prepend(
            vec![reply(
                "2",
                "1",
                Some(json!({
                    "id": "1", "channel_id": "5", "type": 0, "content": "first",
                    "timestamp": "2026-01-01T10:00:00Z", "author": {"id": "2", "username": "user2"},
                })),
            )],
            &media,
        );
        let id = original.id.clone();
        let mut edited = original;
        edited.content = "second".into();
        assert_eq!(timeline.refresh_replies(&id, Some(&edited), &media), [0]);
        assert_eq!(quote(&timeline, 0).as_deref(), Some("@user2: second"));

        // An edit of the reply that leaves the original out keeps the quote.
        let mut again = reply("2", "1", None);
        again.content = "agreed, edited".into();
        assert_eq!(timeline.update(again, &media), Some(Change::Replaced(0)));
        assert_eq!(quote(&timeline, 0).as_deref(), Some("@user2: second"));

        assert_eq!(timeline.refresh_replies(&id, None, &media), [0]);
        assert_eq!(quote(&timeline, 0).as_deref(), Some("deleted"));
    }

    #[test]
    fn a_reply_being_sent_quotes_the_message_as_shown() {
        let mut timeline = Timeline::default();
        timeline.prepend(
            vec![message("1", "2", "2026-01-01T10:00:00Z", "hello")],
            &media(),
        );
        let send = Pending::new(Submit {
            text: "hi back".into(),
            uploads: Vec::new(),
            mentioned: Vec::new(),
            reply: Some(ReplyTo {
                message: serde_json::from_value(json!("1")).unwrap(),
                mention: false,
            }),
        });
        timeline.push_pending(me(), &send);
        assert_eq!(quote(&timeline, 1).as_deref(), Some("user2: hello"));
    }

    #[test]
    fn discarded_pages_can_be_loaded_again_in_both_directions() {
        let mut timeline = Timeline::default();
        let page = |ids: std::ops::Range<u32>| {
            ids.map(|id| {
                message(
                    &id.to_string(),
                    "1",
                    "2026-01-01T10:00:00Z",
                    &id.to_string(),
                )
            })
            .collect::<Vec<_>>()
        };
        timeline.prepend(page(0..6), &media());
        assert_eq!(timeline.trim(4, false), 4..6);
        assert_eq!(timeline.newest_id().unwrap().as_str(), "3");
        for msg in page(4..6) {
            assert!(matches!(
                timeline.receive(msg, &media()),
                Change::Inserted(_)
            ));
        }
        assert_eq!(timeline.trim(4, true), 0..2);
        assert_eq!(timeline.oldest_id().unwrap().as_str(), "2");
        assert_eq!(timeline.prepend(page(0..2), &media()), 2);
        assert_eq!(texts(&timeline), ["0", "1", "2", "3", "4", "5"]);
        let nonce = pending(&mut timeline, "sending");
        assert!(timeline.trim(4, false).is_empty());
        assert_eq!(timeline.trim(4, true), 0..2);
        assert!(timeline.remove_pending(&nonce).is_some());
        assert_eq!(timeline.known_ids.len(), 4);
    }

    fn with_attachments(content: &str, attachments: serde_json::Value) -> Entry {
        let mut message = message("1", "2", "2026-01-01T10:00:00Z", content);
        message.attachments = serde_json::from_value(attachments).expect("attachments");
        Entry::new(message, &media(), &Roles::default())
    }

    fn picture(attachment: &Attachment) -> &Picture {
        match attachment {
            Attachment::Image(picture) => picture,
            Attachment::Clip(_) | Attachment::File { .. } => panic!("expected an image"),
        }
    }

    fn page(messages: &[(&str, &str)]) -> Vec<api::Message> {
        messages
            .iter()
            .map(|(id, text)| message(id, "2", "2026-01-01T10:00:00Z", text))
            .collect()
    }

    fn caught_up(
        timeline: &mut Timeline,
        messages: &[(&str, &str)],
        whole: bool,
    ) -> Option<Vec<Change>> {
        timeline.catch_up(&page(messages), whole, &media())
    }

    #[test]
    fn catching_up_adds_edits_and_removes_what_was_missed() {
        let mut timeline = Timeline::default();
        timeline.prepend(page(&[("10", "a"), ("11", "b"), ("12", "c")]), &media());

        let changes = caught_up(
            &mut timeline,
            &[("11", "b edited"), ("12", "c"), ("13", "d")],
            false,
        )
        .expect("the page reaches back to a known message");

        assert_eq!(texts(&timeline), ["a", "b edited", "c", "d"]);
        assert_eq!(changes, [Change::Replaced(1), Change::Inserted(3)]);

        let changes =
            caught_up(&mut timeline, &[("11", "b edited"), ("13", "d")], false).expect("overlaps");
        assert_eq!(texts(&timeline), ["a", "b edited", "d"]);
        // What already shows as it is isn't redrawn.
        assert_eq!(changes, [Change::Removed(2)]);
    }

    fn reacted(id: &str, reactions: serde_json::Value) -> api::Message {
        let mut message = message(id, "2", "2026-01-01T10:00:00Z", "hi");
        message.reactions = serde_json::from_value(reactions).expect("reactions");
        message
    }

    #[test]
    fn reactions_load_and_change_on_their_message() {
        let mut timeline = Timeline::default();
        let lemon = json!([{"emoji": {"name": "🍋"}, "count": 2, "me": false}]);
        timeline.prepend(vec![reacted("10", lemon)], &media());
        let id: MessageId = serde_json::from_value(json!("10")).expect("id");
        let emoji = api::ReactionEmoji::unicode("🍋");

        let change = timeline.react(&id, |reactions| reactions.set_mine(&emoji, true));
        assert_eq!(change, Some(Change::Replaced(0)));
        let chip = &timeline.reactions(&id).expect("known").chips()[0];
        assert_eq!((chip.count, chip.me), (3, true));

        assert_eq!(
            timeline.react(&id, |reactions| reactions.set_mine(&emoji, true)),
            None
        );
        let unknown: MessageId = serde_json::from_value(json!("99")).expect("id");
        assert_eq!(
            timeline.react(&unknown, |reactions| reactions.clear()),
            None
        );
    }

    #[test]
    fn an_edit_without_reactions_keeps_them() {
        let mut timeline = Timeline::default();
        let lemon = json!([{"emoji": {"name": "🍋"}, "count": 1, "me": true}]);
        timeline.prepend(vec![reacted("10", lemon)], &media());
        timeline.update(
            message("10", "2", "2026-01-01T10:00:00Z", "edited"),
            &media(),
        );
        assert_eq!(timeline.get(0).expect("entry").reactions.chips().len(), 1);
    }

    #[test]
    fn catching_up_redraws_changed_reactions() {
        let mut timeline = Timeline::default();
        timeline.prepend(page(&[("10", "hi")]), &media());
        let lemon = json!([{"emoji": {"name": "🍋"}, "count": 1}]);
        let changes = timeline
            .catch_up(&[reacted("10", lemon)], false, &media())
            .expect("overlaps");
        assert_eq!(changes, [Change::Replaced(0)]);
    }

    #[test]
    fn catching_up_past_a_gap_asks_to_start_over() {
        let mut timeline = Timeline::default();
        timeline.prepend(page(&[("10", "a")]), &media());
        assert_eq!(
            caught_up(&mut timeline, &[("20", "x"), ("21", "y")], false),
            None
        );
        assert_eq!(texts(&timeline), ["a"]);

        timeline.restart(page(&[("20", "x"), ("21", "y")]), &media());
        assert_eq!(texts(&timeline), ["x", "y"]);
    }

    #[test]
    fn catching_up_on_a_whole_history_drops_what_is_gone() {
        let mut timeline = Timeline::default();
        timeline.prepend(page(&[("10", "a"), ("11", "b")]), &media());
        let changes = caught_up(&mut timeline, &[("11", "b")], true).expect("whole history");
        assert_eq!(texts(&timeline), ["b"]);
        assert_eq!(changes[0], Change::Removed(0));
    }

    #[test]
    fn starting_over_keeps_what_is_still_sending() {
        let mut timeline = Timeline::default();
        timeline.prepend(page(&[("10", "a")]), &media());
        pending(&mut timeline, "on its way");
        timeline.restart(page(&[("20", "x")]), &media());
        assert_eq!(texts(&timeline), ["x", "on its way"]);
    }

    #[test]
    fn a_sending_message_names_who_it_mentions() {
        let mut timeline = Timeline::default();
        let send = Pending::new(Submit {
            text: "hi <@7>".into(),
            uploads: Vec::new(),
            mentioned: vec![Named::pill("<@7>", "@Ami").expect("a user pill")],
            reply: None,
        });
        timeline.push_pending(me(), &send);
        assert_eq!(unpadded(&texts(&timeline)[0]), "hi @Ami");
    }

    #[test]
    fn an_attachment_only_message_shows_no_text() {
        let entry = with_attachments(
            "",
            json!([{
                "id": "9", "filename": "cat.gif", "size": 1, "content_type": "image/gif",
                "url": "https://cdn.test/cat.gif",
                "proxy_url": "https://media.test/cat.gif?sig=x",
                "width": 800, "height": 600,
            }]),
        );

        assert!(entry.body.is_none());
        assert!(entry.animates());
        let picture = picture(&entry.attachments[0]);
        assert_eq!(picture.size, size(px(400.), px(300.)));
        assert_eq!(
            picture.thumbnail(2., false),
            "https://media.test/cat.gif?sig=x&format=webp&width=800&height=600&animated=false"
        );
        assert_eq!(
            picture.thumbnail(2., true),
            "https://media.test/cat.gif?sig=x&width=400&height=300&animated=true"
        );
        assert_eq!(picture.full.as_deref(), Some("https://cdn.test/cat.gif"));
    }

    #[test]
    fn text_comes_with_its_picture() {
        let entry = with_attachments(
            "look",
            json!([{
                "id": "9", "filename": "cat.png", "size": 1, "content_type": "image/png",
                "proxy_url": "https://media.test/cat.png",
            }]),
        );

        assert!(
            matches!(&entry.body, Some(Body::Text(content)) if paragraph(content).text == "look")
        );
        assert!(!entry.animates());
        let picture = picture(&entry.attachments[0]);
        assert_eq!(picture.size, size(px(300.), px(200.)));
        assert_eq!(
            picture.thumbnail(2., false),
            "https://media.test/cat.png?format=webp&width=600&height=400&animated=false"
        );
        assert!(!picture.animated);
        assert_eq!(picture.full.as_deref(), Some("https://media.test/cat.png"));
    }

    fn with_embeds(content: &str, embeds: serde_json::Value) -> Entry {
        let mut message = message("1", "2", "2026-01-01T10:00:00Z", content);
        message.embeds = serde_json::from_value(embeds).expect("embeds");
        Entry::new(message, &media(), &Roles::default())
    }

    #[test]
    fn a_gif_link_shows_only_the_gif() {
        let entry = with_embeds(
            "https://tenor.test/view/cat-1",
            json!([{
                "type": "gifv", "url": "https://tenor.test/view/cat-1",
                "provider": {"name": "Tenor"},
                "thumbnail": {
                    "url": "https://cdn.tenor.test/cat.gif",
                    "proxy_url": "https://media.test/cat.gif", "content_type": "image/gif",
                },
            }]),
        );

        assert!(entry.body.is_none());
        assert!(matches!(entry.embeds.as_ref(), [EmbedView::Media(_)]));
        assert_eq!(entry.source_text, "https://tenor.test/view/cat-1");
        assert!(entry.animates());
    }

    #[test]
    fn links_in_text_stay_beside_their_card() {
        let url = "https://a.test/post";
        let entry = with_embeds(
            &format!("read {url}"),
            json!([{"type": "link", "url": url, "title": "Post"}]),
        );

        let Some(Body::Text(document)) = &entry.body else {
            panic!("expected text");
        };
        let rich = paragraph(document);
        let spans: Vec<_> = rich
            .spans
            .iter()
            .map(|span| (&rich.text[span.range.clone()], &span.kind))
            .collect();
        assert_eq!(spans, [(url, &SpanKind::Link(url.into()))]);
        assert!(matches!(entry.embeds.as_ref(), [EmbedView::Card(_)]));
        assert!(!entry.animates());
    }

    #[test]
    fn embeds_alone_need_no_notice() {
        let entry = with_embeds("", json!([{"type": "rich", "title": "From a bot"}]));
        assert!(entry.body.is_none());
    }

    #[test]
    fn a_video_attachment_plays_in_place() {
        let entry = with_attachments(
            "",
            json!([{
                "id": "9", "filename": "clip.mp4", "size": 1, "content_type": "video/mp4",
                "url": "https://cdn.test/clip.mp4",
                "proxy_url": "https://media.test/clip.mp4",
                "width": 1920, "height": 1080,
            }]),
        );

        let Attachment::Clip(clip) = &entry.attachments[0] else {
            panic!("expected a clip");
        };
        assert_eq!(clip.mode, Playback::Watch);
        assert_eq!(clip.url, "https://media.test/clip.mp4");
        assert_eq!(clip.page.as_deref(), Some("https://cdn.test/clip.mp4"));
        assert_eq!(clip.still.size, size(px(400.), px(225.)));
        assert_eq!(
            clip.still.thumbnail(2., false),
            "https://media.test/clip.mp4?format=webp&width=800&height=450&animated=false"
        );
        assert!(!entry.animates());
    }

    #[test]
    fn other_files_show_their_name_and_size() {
        let entry = with_attachments(
            "",
            json!([{
                "id": "9", "filename": "notes.pdf", "size": 1_258_291,
                "content_type": "application/pdf", "url": "https://cdn.test/notes.pdf",
            }]),
        );

        assert!(entry.body.is_none());
        let Attachment::File { name, size, url } = &entry.attachments[0] else {
            panic!("expected a file");
        };
        assert_eq!(
            (name.as_ref(), size.as_ref(), url.as_deref()),
            ("notes.pdf", "1.2 MB", Some("https://cdn.test/notes.pdf"))
        );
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
    fn the_first_message_of_each_day_gets_a_divider() {
        let mut timeline = Timeline::default();
        // Noon UTC a day apart lands on different local days in every zone.
        timeline.prepend(
            vec![
                message("1", "1", "2026-01-01T12:00:00Z", "one"),
                message("2", "1", "2026-01-01T12:01:00Z", "two"),
                message("3", "1", "2026-01-02T12:00:00Z", "next day"),
            ],
            &media(),
        );

        let starts: Vec<bool> = (0..3).map(|i| timeline.starts_day(i)).collect();
        assert_eq!(starts, [true, false, true]);
        assert!(!timeline.continues_group(2));
    }

    #[test]
    fn day_labels_name_today_and_yesterday() {
        let today = ZonedDateTime::now().date();
        assert_eq!(day_label(today), "Today");
        assert_eq!(day_label(today.yesterday().unwrap()), "Yesterday");
        let long_ago = jiff::civil::date(2026, 1, 2);
        assert_eq!(day_label(long_ago), "Friday, January 2, 2026");
    }

    #[test]
    fn stamps_name_today_and_yesterday_and_date_older_days() {
        let today = ZonedDateTime::now().date();
        assert_eq!(stamp(today, "14:02"), "Today at 14:02");
        assert_eq!(
            stamp(today.yesterday().unwrap(), "09:30"),
            "Yesterday at 09:30"
        );
        assert_eq!(
            stamp(jiff::civil::date(2026, 1, 2), "23:59"),
            "02/01/2026 23:59"
        );
    }

    #[test]
    fn sends_confirm_in_place() {
        let mut timeline = Timeline::default();
        let first = pending(&mut timeline, "one");
        let second = pending(&mut timeline, "two");

        let change = timeline.confirm(
            &first,
            message("9", "1", "2026-01-01T10:00:00Z", "one"),
            &media(),
        );

        assert_eq!(change, Some(Change::Replaced(0)));
        assert!(matches!(
            timeline.get(0).unwrap().delivery,
            Delivery::Sent(_)
        ));
        assert!(matches!(
            &timeline.get(1).unwrap().delivery,
            Delivery::Sending(nonce) if nonce == &second
        ));
    }

    #[test]
    fn a_failed_send_waits_for_a_retry() {
        let mut timeline = Timeline::default();
        let nonce = pending(&mut timeline, "hi");

        timeline.fail(&nonce, "offline".into());
        assert!(matches!(
            &timeline.get(0).unwrap().delivery,
            Delivery::Failed { error, .. } if error == "offline"
        ));

        timeline.retry(&nonce);
        assert!(matches!(
            &timeline.get(0).unwrap().delivery,
            Delivery::Sending(sending) if sending == &nonce
        ));
    }

    #[test]
    fn reopening_a_channel_restores_failed_attachment_rows() {
        let mut timeline = Timeline::default();
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("cat.png");
        std::fs::write(&path, b"image data").unwrap();
        let metadata = path.metadata().unwrap();
        let uploads = vec![api::AttachmentUpload::new(
            "cat.png".into(),
            "image/png",
            path,
            &metadata,
        )];
        let mut send = Pending::new(Submit {
            text: "".into(),
            uploads,
            mentioned: Vec::new(),
            reply: None,
        });
        send.error = Some("offline".into());
        timeline.push_pending(me(), &send);

        let row = timeline.get(0).unwrap();
        assert!(row.body.is_none());
        assert!(
            matches!(&row.attachments[..], [Attachment::File { name, .. }] if name == "cat.png")
        );
        assert!(matches!(&row.delivery, Delivery::Failed { nonce, .. } if nonce == &send.nonce));
        assert_eq!(row.sent_at, send.submitted_at);
    }

    #[test]
    fn describes_messages_it_cannot_show() {
        let mut join = message("1", "2", "2026-01-01T10:00:00Z", "");
        join.kind = MessageKind::UserJoin;
        let mut timeline = Timeline::default();
        let empty = message("2", "2", "2026-01-01T10:01:00Z", "");
        timeline.prepend(vec![join, empty], &media());

        assert_eq!(
            texts(&timeline),
            ["user2 joined.", "Sent a message lemon can't show yet."]
        );
    }

    #[test]
    fn live_messages_land_before_pending_sends() {
        let mut timeline = Timeline::default();
        timeline.prepend(
            vec![message("1", "2", "2026-01-01T10:00:00Z", "old")],
            &media(),
        );
        pending(&mut timeline, "mine");

        let change = timeline.receive(message("2", "2", "2026-01-01T10:01:00Z", "new"), &media());

        assert_eq!(change, Change::Inserted(1));
        assert_eq!(texts(&timeline), ["old", "new", "mine"]);
    }

    #[test]
    fn our_echo_settles_the_pending_send_once() {
        let mut timeline = Timeline::default();
        let nonce = pending(&mut timeline, "hi");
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
    }

    #[test]
    fn send_confirmation_deduplicates_history_loaded_after_reopening() {
        let mut timeline = Timeline::default();
        let nonce = pending(&mut timeline, "hi");
        let sent = message("9", "1", "2026-01-01T10:00:00Z", "hi");
        timeline.prepend(vec![sent.clone()], &media());

        assert_eq!(
            timeline.confirm(&nonce, sent, &media()),
            Some(Change::Removed(1))
        );
        assert_eq!(texts(&timeline), ["hi"]);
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
    fn mentions_reach_the_tagged_users_and_everyone() {
        let mut tagged = message("1", "2", "2026-01-01T10:00:00Z", "<@1> hi");
        tagged.mentions =
            vec![serde_json::from_value(json!({"id": "1", "username": "me"})).unwrap()];
        let mut everyone = message("2", "2", "2026-01-01T10:01:00Z", "@everyone");
        everyone.mention_everyone = true;
        let plain = message("3", "2", "2026-01-01T10:02:00Z", "<@1> hi");
        let mut timeline = Timeline::default();
        timeline.prepend(vec![tagged, everyone, plain], &media());

        let mentioned: Vec<bool> = (0..3)
            .map(|index| timeline.get(index).unwrap().mentions(&me().id))
            .collect();
        assert_eq!(mentioned, [true, true, false]);
        assert_eq!(texts(&timeline)[0], "\u{2005}\u{2060}@me\u{2005} hi");
    }

    #[test]
    fn relabels_role_mentions_when_roles_load() {
        let mut timeline = Timeline::default();
        timeline.prepend(
            vec![
                message("1", "2", "2026-01-01T10:00:00Z", "plain"),
                message("2", "2", "2026-01-01T10:01:00Z", "hi <@&9>"),
            ],
            &media(),
        );
        let role =
            serde_json::from_value(json!({"id": "9", "name": "mods", "color": 0, "position": 1}))
                .expect("role");

        assert_eq!(
            timeline.set_roles(Arc::new(Roles::new(
                &serde_json::from_value(json!("1")).expect("guild"),
                vec![role]
            ))),
            [1]
        );
        let Some(Body::Text(document)) = &timeline.get(1).expect("entry").body else {
            panic!("text body");
        };
        let rich = paragraph(document);
        assert!(rich.text.contains("@mods"));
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
