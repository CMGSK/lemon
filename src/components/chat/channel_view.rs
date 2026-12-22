use std::cell::RefCell;
use std::collections::HashMap;
use std::ops::Range;
use std::time::Duration;

use gpui_kit::assets::IconName;
use gpui_kit::base::motion::{Transition, transition};
use gpui_kit::component::input::InputContent;
use gpui_kit::component::{h_flex, scroll::ScrollableElement as _, spinner::Spinner, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use super::channel_welcome::{ChannelWelcome, channel_label};
use super::composer::{Composer, ReplyEvent, Replying, Submit};
pub use super::composer::{LemonWish, Typed};
use super::day_divider::DayDivider;
use super::history_pill::HistoryPill;
use super::hover_scope::HoverScope;
use super::image_preview::ImagePreview;
use super::mention_completion::{MentionCompletion, MentionContext};
use super::mention_query::MAX_MEMBERS;
use super::message_editor::{EditorEvent, MessageEditor};
use super::message_row::MessageRow;
use super::row_motion::{Motion, RowMotions};
use super::send_queue::{Nonce, Pending, SendFinished, SendQueue};
use super::timeline::{Author, Change, Delivery, Entry, Timeline, day_label};
use crate::api::{
    self, AttachmentLimits, ChannelId, ChannelKind, MessageEvent, MessageId, MessagePage,
    ReactionEmoji, Session, UserId,
};
use crate::components::channel_list::ChannelSelected;
use crate::components::emoji_picker::recents;
use crate::components::profile_trigger::{ProfileRequested, emit_from};
use crate::components::react_actions::ReactActions;
use crate::components::smooth_scroll::SmoothScroll;
use crate::design::button;
use crate::design::surface::Tip as _;
use crate::design::tokens::Tokens;
use crate::guild_roles::{ChannelPermissions, GuildRoles, MANAGE_MESSAGES};
use crate::member_directory::GuildDirectoryUpdated;
use crate::prefetch;
use crate::runtime::{RUNTIME, spawn_request};

pub const PAGE_SIZE: usize = 50;
const PREFETCH_ROWS: usize = 40;
/// Six pages leave room to reverse direction during a fetch.
const WINDOW_ROWS: usize = PAGE_SIZE * 6;
const LIST_OVERDRAW: Pixels = px(400.);
const JUMP_BUTTON_TRANSITION: Duration = Duration::from_millis(200);
/// Brief hover-intent delay before starting GIF / looping clip playback so
/// scrolling past animated rows under a stationary cursor doesn't trigger
/// parallel GIF decodes and GStreamer pipelines.
const HOVER_PLAY_DELAY: Duration = Duration::from_millis(120);
/// How long a message stays marked after jumping to it.
const JUMP_HIGHLIGHT: Duration = Duration::from_secs(2);
/// The least room left above a message jumped to, as Fluxer leaves.
const REVEAL_PADDING: Pixels = px(16.);

pub struct ChannelView {
    emotes: Option<Entity<crate::components::server_emotes::GuildEmotes>>,
    emotes_changed: Option<Subscription>,
    session: Session,
    sends: Entity<SendQueue>,
    channel: ChannelId,
    name: SharedString,
    kind: ChannelKind,
    me: Author,
    timeline: Timeline,
    scroller: ListState,
    scrolled_up: bool,
    jump_button: Entity<JumpButton>,
    history_pill: Entity<HistoryPill>,
    composer: Entity<Composer>,
    history: History,
    /// Complete while we have the live end. When reading further back,
    /// newer pages are fetched again as the reader scrolls down.
    newer: History,
    live_during_fetch: bool,
    /// Isolated leaf views for rows that animate on hover (animated avatar,
    /// GIF, looping clip), so row hover never re-renders `ChannelView`.
    animated_rows: RefCell<HashMap<RowKey, Entity<AnimatedMessageRow>>>,
    /// Rows arriving, settling after a send, or showing why one failed.
    row_motions: RowMotions<RowKey>,
    /// The message just jumped to, until the timer clears it.
    jumped: Option<(api::MessageId, Task<()>)>,
    /// The messages around one being jumped to that isn't loaded.
    _fetching_jump: Option<Task<()>>,
    editing: Option<Editing>,
    permissions: Option<ChannelPermissions>,
    _catching_up: Option<Task<()>>,
    _subscriptions: [Subscription; 6],
    _roles_loaded: Option<Subscription>,
    _directory_updated: Option<Subscription>,
}

struct Editing {
    id: MessageId,
    editor: Entity<MessageEditor>,
    _saving: Option<Task<()>>,
    _events: Subscription,
}

#[derive(Clone, PartialEq, Eq, Hash)]
enum RowKey {
    Sent(api::MessageId),
    Pending(Nonce),
}

impl RowKey {
    fn of(delivery: &Delivery) -> Self {
        match delivery {
            Delivery::Sent(id) => Self::Sent(id.clone()),
            Delivery::Sending(nonce) | Delivery::Failed { nonce, .. } => {
                Self::Pending(nonce.clone())
            }
        }
    }
}

/// Floating "Jump to latest" pill isolated in its own leaf view so its
/// fade-in/fade-out `transition` animates only the button and never marks
/// `ChannelView` as `owner_animating` (which would disable `gpui-fast`'s GPU
/// scroll layer).
struct JumpButton {
    channel_key: SharedString,
    shown: bool,
    channel: WeakEntity<ChannelView>,
}

impl JumpButton {
    fn set_shown(&mut self, shown: bool, cx: &mut Context<Self>) {
        if self.shown != shown {
            self.shown = shown;
            cx.notify();
        }
    }
}

impl Render for JumpButton {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let jump_visibility = transition(
            (ElementId::from(self.channel_key.clone()), "jump-visibility"),
            if self.shown { 1. } else { 0. },
            Transition::new(JUMP_BUTTON_TRANSITION),
            window,
            cx,
        );
        if jump_visibility <= 0. {
            return Empty.into_any_element();
        }
        let t = Tokens::get(cx);
        let (jump_bg, jump_ink, jump_shadow) = (t.raised, t.ink, t.float_shadow());
        let channel = self.channel.clone();
        div()
            .absolute()
            .left_0()
            .right_0()
            .bottom(rems(0.5 + jump_visibility * 0.5))
            .flex()
            .justify_center()
            .opacity(jump_visibility)
            .child(
                div().occlude().child(
                    button::icon_tile(
                        (ElementId::from(self.channel_key.clone()), "jump-to-latest"),
                        IconName::ArrowDown,
                        cx,
                    )
                    .size(px(34.))
                    .rounded_full()
                    .bg(jump_bg)
                    .text_color(jump_ink)
                    .shadow(jump_shadow)
                    .tip("Jump to latest")
                    .on_click(move |_, _, cx| {
                        let _ = channel.update(cx, |this, cx| this.scroll_to_end(cx));
                    }),
                ),
            )
            .into_any_element()
    }
}

/// Isolated leaf view for a single animated message row so hovering in/out
/// toggles `.playing(...)` only for that row without re-rendering
/// `ChannelView` or any sibling rows.
struct AnimatedMessageRow {
    channel: WeakEntity<ChannelView>,
    index: usize,
    playing: bool,
    /// What the row's hover listener last heard. gpui-fast holds listeners
    /// still while the wheel scrolls but hides `.hover()` styles in every
    /// frame it draws then, and a playing GIF draws frames, so the row paints
    /// its highlight from this.
    hovered: bool,
    hover_delay: Option<Task<()>>,
}

impl AnimatedMessageRow {
    fn set_index(&mut self, index: usize) {
        self.index = index;
    }
}

impl Render for AnimatedMessageRow {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let Some(channel) = self.channel.upgrade() else {
            return Empty.into_any_element();
        };
        let playing = self.playing;
        let on_hover = cx.listener(|this, hovered: &bool, _, cx| {
            if this.hovered != *hovered {
                this.hovered = *hovered;
                cx.notify();
            }
            if *hovered {
                if this.playing || this.hover_delay.is_some() {
                    return;
                }
                this.hover_delay = Some(cx.spawn(async move |this, cx| {
                    cx.background_executor().timer(HOVER_PLAY_DELAY).await;
                    let _ = this.update(cx, |this, cx| {
                        this.hover_delay = None;
                        if !this.playing {
                            this.playing = true;
                            cx.notify();
                        }
                    });
                }));
            } else {
                this.hover_delay = None;
                if this.playing {
                    this.playing = false;
                    cx.notify();
                }
            }
        });
        let this = channel.read(cx);
        let Some(entry) = this.timeline.get(self.index) else {
            return Empty.into_any_element();
        };
        let pose = this
            .row_motions
            .pose(&RowKey::of(&entry.delivery), window, cx);
        let row = build_message_row(this, &channel, entry, self.index, cx)
            .pose(pose)
            .playing(playing)
            .highlighted(self.hovered)
            .on_hover(on_hover);
        row.into_any_element()
    }
}

/// The newest page of a channel's messages, oldest first.
pub type NewestPage = prefetch::Pending<Vec<api::Message>>;

/// Fetches a channel's newest page.
pub fn newest_page(session: &Session, channel: &ChannelId) -> NewestPage {
    let (session, channel) = (session.clone(), channel.clone());
    prefetch::request(async move {
        session
            .messages(&channel, MessagePage::Latest, PAGE_SIZE)
            .await
    })
}

impl EventEmitter<ImagePreview> for ChannelView {}

impl EventEmitter<ProfileRequested> for ChannelView {}

impl EventEmitter<Typed> for ChannelView {}

impl EventEmitter<LemonWish> for ChannelView {}

/// Asks for the emoji picker beside `beside`, to react to `message` with.
pub struct ReactionPickRequested {
    pub message: Option<MessageId>,
    pub beside: Bounds<Pixels>,
}

impl EventEmitter<ReactionPickRequested> for ChannelView {}

/// Asks to confirm deleting `message`, with why the last try failed.
pub struct DeleteRequested {
    pub message: MessageId,
    pub error: Option<SharedString>,
}

impl EventEmitter<DeleteRequested> for ChannelView {}

enum History {
    Idle,
    Loading { _request: Task<()> },
    Complete,
    Failed(SharedString),
}

impl ChannelView {
    pub fn has_draft(&self, cx: &App) -> bool {
        self.composer.read(cx).has_draft(cx)
    }

    pub fn paste(&self, window: &mut Window, cx: &mut App) {
        self.composer
            .update(cx, |composer, cx| composer.paste(window, cx));
    }

    pub fn channel_id(&self) -> &ChannelId {
        &self.channel
    }

    pub fn name(&self) -> &SharedString {
        &self.name
    }

    pub fn new(
        sends: Entity<SendQueue>,
        me: Author,
        channel: &ChannelSelected,
        limits: AttachmentLimits,
        newest: NewestPage,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let queue = sends.read(cx);
        let session = queue.session().clone();
        let pending = queue.pending(&channel.id);
        let mut timeline = Timeline::default();
        for send in pending {
            timeline.push_pending(me.clone(), send);
        }
        let count = pending.len();
        let scroller = ListState::new(count, ListAlignment::Top, LIST_OVERDRAW);
        scroller.set_follow_mode(FollowMode::Tail);
        let weak = cx.weak_entity();
        scroller.set_scroll_handler(move |_, _, cx| {
            let weak = weak.clone();
            cx.defer(move |cx| {
                let _ = weak.update(cx, |this, cx| this.on_scrolled(cx));
            });
        });
        let jump_key = SharedString::from(channel.id.as_str().to_owned());
        let jump_channel = cx.weak_entity();
        let jump_button = cx.new(|_| JumpButton {
            channel_key: jump_key,
            shown: false,
            channel: jump_channel,
        });
        let history_pill = cx.new(|_| HistoryPill::new());
        let target = channel_label(&channel.name, channel.kind);
        let composer = cx.new(|cx| Composer::new(format!("Message {target}"), limits, window, cx));

        let subscriptions = [
            cx.subscribe(&composer, |this, _, submission: &Submit, cx| {
                this.send(submission.clone(), cx)
            }),
            cx.subscribe(&sends, |this, _, event: &SendFinished, cx| {
                this.send_finished(event, cx)
            }),
            cx.subscribe_in(
                &composer,
                window,
                |this, _, event: &ReplyEvent, window, cx| match event {
                    ReplyEvent::Jump(id) => this.jump_to(id, window, cx),
                    ReplyEvent::Changed => this.refresh_rows(cx),
                },
            ),
            cx.subscribe(
                &composer,
                |_, _, request: &super::composer::EmojiPickRequested, cx| {
                    cx.emit(ReactionPickRequested {
                        message: None,
                        beside: request.0,
                    });
                },
            ),
            cx.subscribe(&composer, |_, _, _: &Typed, cx| cx.emit(Typed)),
            cx.subscribe(&composer, |_, _, wish: &LemonWish, cx| {
                cx.emit(LemonWish { lemon: wish.lemon })
            }),
        ];

        let mut this = Self {
            session,
            emotes: None,
            emotes_changed: None,
            sends,
            channel: channel.id.clone(),
            name: channel.name.clone(),
            kind: channel.kind,
            me,
            timeline,
            scroller,
            scrolled_up: false,
            jump_button,
            history_pill,
            composer,
            history: History::Idle,
            newer: History::Complete,
            live_during_fetch: false,
            animated_rows: RefCell::new(HashMap::new()),
            row_motions: RowMotions::default(),
            jumped: None,
            _fetching_jump: None,
            editing: None,
            permissions: None,
            _catching_up: None,
            _subscriptions: subscriptions,
            _roles_loaded: None,
            _directory_updated: None,
        };
        this.load(newest, cx);
        this
    }

    pub fn in_guild(mut self, mentions: MentionContext, cx: &mut Context<Self>) -> Self {
        self.permissions = Some(mentions.permissions.clone());
        let roles = mentions.permissions.roles.clone();
        let guild = mentions.permissions.guild.clone();
        let directory = mentions.permissions.directory.clone();
        roles.update(cx, |roles, cx| roles.load(cx));
        let completion = cx.new(|cx| MentionCompletion::new(mentions, cx));
        self.composer
            .update(cx, |composer, cx| composer.suggest_mentions(completion, cx));
        self.sync_recent_speakers(cx);
        self.relabel(&roles, cx);
        self._roles_loaded = Some(cx.observe(&roles, |this, roles, cx| this.relabel(&roles, cx)));
        self._directory_updated = Some(cx.subscribe(
            &directory,
            move |this, _, event: &GuildDirectoryUpdated, cx| {
                if event.0 == guild {
                    this.refresh_rows(cx);
                }
            },
        ));

        self
    }

    fn sync_recent_speakers(&self, cx: &mut Context<Self>) {
        if !self.composer.read(cx).has_mentions() {
            return;
        }
        let speakers = self.timeline.recent_speakers(MAX_MEMBERS);
        self.composer.update(cx, |composer, cx| {
            composer.set_recent_speakers(speakers, cx)
        });
    }

    fn load_older(&mut self, cx: &mut Context<Self>) {
        if !matches!(self.history, History::Idle) {
            return;
        }
        let (session, channel) = (self.session.clone(), self.channel.clone());
        let before = self.timeline.oldest_id().cloned();
        let page = prefetch::request(async move {
            session
                .messages(
                    &channel,
                    before
                        .as_ref()
                        .map_or(MessagePage::Latest, MessagePage::Before),
                    PAGE_SIZE,
                )
                .await
        });
        self.load(page, cx);
    }

    fn load_newer(&mut self, cx: &mut Context<Self>) {
        if !matches!(self.newer, History::Idle) {
            return;
        }
        self.live_during_fetch = false;
        let Some(after) = self.timeline.newest_id().cloned() else {
            self.scroll_to_end(cx);
            return;
        };
        let session = self.session.clone();
        let channel = self.channel.clone();
        let page = prefetch::request(async move {
            session
                .messages(&channel, MessagePage::After(&after), PAGE_SIZE)
                .await
        });
        if let Some(request) = prefetch::deliver(self, page, cx, Self::take_newer) {
            self.newer = History::Loading { _request: request };
        }
    }

    fn take_newer(
        &mut self,
        page: Result<Vec<api::Message>, SharedString>,
        cx: &mut Context<Self>,
    ) {
        let page = match page {
            Ok(page) => page,
            Err(error) => {
                self.newer = History::Failed(error);
                cx.notify();
                return;
            }
        };
        let complete = page.len() < PAGE_SIZE && !self.live_during_fetch;
        let old_len = self.timeline.len();
        for message in page {
            self.timeline.receive(message, self.session.media());
        }
        let added = self.timeline.len() - old_len;
        self.newer = if complete {
            History::Complete
        } else {
            History::Idle
        };
        if added > 0 {
            self.scroller.pause_following_tail();
            self.splice_scroller(old_len..old_len, added);
            self.trim_history(cx);
            self.sync_recent_speakers(cx);
        }
        if self.live_during_fetch && added < PAGE_SIZE {
            self.load_newer(cx);
        }
        cx.notify();
    }

    fn trim_history(&mut self, cx: &mut Context<Self>) {
        let len = self.timeline.len();
        if len <= WINDOW_ROWS {
            return;
        }
        let top = self.scroller.logical_scroll_top().item_ix;
        let from_front = self.scroller.is_following_tail() || top >= len / 2;
        // A slow request can finish after the reader has reversed direction.
        // Never discard the viewport or a page being used as a cursor.
        if (from_front && matches!(self.history, History::Loading { .. }))
            || (!from_front && matches!(self.newer, History::Loading { .. }))
        {
            return;
        }
        let keep = if from_front {
            WINDOW_ROWS.max(len.saturating_sub(top))
        } else {
            WINDOW_ROWS.max(top + WINDOW_ROWS / 2)
        };
        let removed = self.timeline.trim(keep, from_front);
        if removed.is_empty() {
            return;
        }
        if from_front {
            self.history = History::Idle;
        } else {
            self._catching_up = None;
            self.newer = History::Idle;
        }
        self.splice_scroller(removed, 0);
        self.remeasure_scroller(0..1);
        self.sync_animated_rows(cx);
    }

    fn load(&mut self, page: prefetch::Pending<Vec<api::Message>>, cx: &mut Context<Self>) {
        if let Some(request) = prefetch::deliver(self, page, cx, Self::take_page) {
            self.history = History::Loading { _request: request };
            if self.timeline.is_empty() {
                cx.notify();
            } else {
                self.sync_history_pill(cx);
            }
        }
    }

    fn take_page(&mut self, page: Result<Vec<api::Message>, SharedString>, cx: &mut Context<Self>) {
        self.history = match page {
            Ok(page) => {
                let complete = page.len() < PAGE_SIZE;
                self.acknowledge(&page, cx);
                let added = self.timeline.prepend(page, self.session.media());
                self.sync_recent_speakers(cx);
                self.sync_animated_rows(cx);
                self.splice_scroller(0..0, added);
                // The old first row may lose its day divider, and the new
                // first one may gain the channel welcome.
                self.remeasure_scroller(0..1);
                self.remeasure_scroller(added..added + 1);
                if complete {
                    History::Complete
                } else {
                    History::Idle
                }
            }
            Err(error) => History::Failed(error),
        };
        self.trim_history(cx);
        self.sync_history_pill(cx);
        cx.notify();
    }

    /// Settles sends that `page` shows were delivered.
    fn acknowledge(&mut self, page: &[api::Message], cx: &mut Context<Self>) {
        let confirmed = self.sends.update(cx, |sends, _| {
            page.iter()
                .filter_map(|message| sends.acknowledge(message))
                .collect::<Vec<_>>()
        });
        for nonce in confirmed {
            if let Some(change) = self.timeline.remove_pending(&nonce) {
                self.apply_change(change, cx);
            }
        }
    }

    /// Brings the view up to date with `newest` after it was out of sight,
    /// where live events for it may have been missed.
    pub fn catch_up(&mut self, newest: NewestPage, cx: &mut Context<Self>) {
        if !matches!(self.newer, History::Complete) {
            return;
        }
        match (&self.history, self.timeline.oldest_id()) {
            // The first page is still on its way, and is as new.
            (History::Loading { .. }, None) => return,
            (History::Failed(_), None) => return self.load(newest, cx),
            _ => {}
        }
        self._catching_up = prefetch::deliver(self, newest, cx, Self::caught_up);
    }

    fn caught_up(
        &mut self,
        newest: Result<Vec<api::Message>, SharedString>,
        cx: &mut Context<Self>,
    ) {
        // What is shown stays when the check fails; live events still apply.
        let Ok(page) = newest else { return };
        self.acknowledge(&page, cx);
        let whole = page.len() < PAGE_SIZE;
        let media = self.session.media();
        match self.timeline.catch_up(&page, whole, media) {
            Some(changes) => {
                if !changes.is_empty() {
                    self.sync_recent_speakers(cx);
                }
                for change in changes {
                    self.apply_change(change, cx);
                }
                self.trim_history(cx);
            }
            None => {
                // Too much was missed to fill in: start over from the newest.
                self.timeline.restart(page, media);
                self.sync_recent_speakers(cx);
                self.animated_rows.borrow_mut().clear();
                self.history = if whole {
                    History::Complete
                } else {
                    History::Idle
                };
                let count = self.timeline.len();
                self.scroller.reset(count);
                self.scroller.set_follow_mode(FollowMode::Tail);
                self.set_scrolled_up(false, cx);
                self.sync_history_pill(cx);
                cx.notify();
            }
        }
    }

    fn retry_history(&mut self, cx: &mut Context<Self>) {
        if matches!(self.newer, History::Failed(_)) {
            self.newer = History::Idle;
            self.load_newer(cx);
        } else {
            self.history = History::Idle;
            self.load_older(cx);
        }
        cx.notify();
    }

    pub(in crate::components) fn set_emotes(
        &mut self,
        emotes: Option<Entity<crate::components::server_emotes::GuildEmotes>>,
        cx: &mut Context<Self>,
    ) {
        self.emotes_changed = emotes.as_ref().map(|emotes| {
            cx.observe(emotes, |this, _, cx| {
                this.remeasure_scroller(0..this.scroller.item_count());
                this.refresh_rows(cx);
            })
        });
        self.emotes = emotes;
        self.remeasure_scroller(0..self.scroller.item_count());
    }

    pub(in crate::components) fn emotes(
        &self,
    ) -> Option<Entity<crate::components::server_emotes::GuildEmotes>> {
        self.emotes.clone()
    }

    pub(in crate::components) fn insert_emoji(
        &mut self,
        emoji: ReactionEmoji,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.composer
            .update(cx, |composer, cx| composer.insert_emoji(emoji, window, cx));
    }

    fn send(&mut self, mut submission: Submit, cx: &mut Context<Self>) {
        if !matches!(self.newer, History::Complete) {
            self.scroll_to_end(cx);
        }
        if let Some(emotes) = &self.emotes {
            submission.text =
                super::content::expand_emotes(&submission.text, &emotes.read(cx).emojis).into();
        }
        let send = Pending::new(submission);
        self.timeline.push_pending(self.me.clone(), &send);
        self.row_motions
            .start(RowKey::Pending(send.nonce.clone()), Motion::Arrive);
        let at = self.scroller.item_count();
        self.splice_scroller(at..at, 1);
        self.scroller.set_follow_mode(FollowMode::Tail);
        self.scroller.scroll_to_end();
        self.set_scrolled_up(false, cx);
        self.sends
            .update(cx, |sends, cx| sends.enqueue(&self.channel, send, cx));
        cx.notify();
    }

    /// Turns this account's `emoji` on `message` on or off. Shows it at once
    /// and takes it back if the server refuses.
    pub fn react(
        &mut self,
        message: &MessageId,
        emoji: ReactionEmoji,
        mine: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(change) = self
            .timeline
            .react(message, |reactions| reactions.set_mine(&emoji, mine))
        else {
            return;
        };
        self.apply_change(change, cx);
        if mine && emoji.id.is_none() {
            recents::remember(&emoji.name, cx);
        }
        let (session, channel, id) = (self.session.clone(), self.channel.clone(), message.clone());
        let sent = emoji.clone();
        spawn_request(
            window,
            cx,
            async move {
                if mine {
                    session.add_reaction(&channel, &id, &sent).await
                } else {
                    session.remove_reaction(&channel, &id, &sent).await
                }
            },
            {
                let message = message.clone();
                move |this, result, _, cx| {
                    if result.is_err()
                        && let Some(change) = this
                            .timeline
                            .react(&message, |reactions| reactions.set_mine(&emoji, !mine))
                    {
                        this.apply_change(change, cx);
                    }
                }
            },
        )
        .detach();
    }

    /// Flips this account's `emoji` on `message`, as clicking its chip does.
    pub fn toggle_reaction(
        &mut self,
        message: &MessageId,
        emoji: ReactionEmoji,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let mine = self
            .timeline
            .reactions(message)
            .is_some_and(|reactions| reactions.mine(&emoji));
        self.react(message, emoji, !mine, window, cx);
    }

    fn retry_send(&mut self, nonce: &Nonce, cx: &mut Context<Self>) {
        if self
            .sends
            .update(cx, |sends, cx| sends.retry(&self.channel, nonce, cx))
            && let Some(change) = self.timeline.retry(nonce)
        {
            self.apply_change(change, cx);
        }
    }

    fn send_finished(&mut self, event: &SendFinished, cx: &mut Context<Self>) {
        if event.channel != self.channel {
            return;
        }
        let pending = RowKey::Pending(event.nonce.clone());
        let change = match &event.result {
            Ok(message) => {
                let change =
                    self.timeline
                        .confirm(&event.nonce, message.clone(), self.session.media());
                if let Some(Change::Replaced(at)) = change
                    && let Some(entry) = self.timeline.get(at)
                {
                    let sent = RowKey::of(&entry.delivery);
                    self.row_motions.rekey(&pending, sent.clone());
                    self.row_motions.start(sent, Motion::Settle);
                }
                change
            }
            Err(error) => {
                self.row_motions.start(pending, Motion::Fail);
                self.timeline.fail(&event.nonce, error.clone())
            }
        };
        if let Some(change) = change {
            self.apply_change(change, cx);
            self.trim_history(cx);
        }
    }

    pub fn apply_live(&mut self, event: MessageEvent, cx: &mut Context<Self>) {
        if *event.channel_id() != self.channel {
            return;
        }
        let media = self.session.media();
        let mut replies = Vec::new();
        let change = match event {
            // Appending a live event across an unloaded gap would skip
            // messages on the next "after" fetch.
            MessageEvent::Created(_) if !matches!(self.newer, History::Complete) => {
                self.live_during_fetch = true;
                return;
            }
            MessageEvent::Created(message) => {
                let change = self.timeline.receive(message, media);
                match change {
                    Change::Inserted(at) if at + 1 == self.timeline.len() => {
                        // Rises in only where you'd watch it land.
                        if !self.scrolled_up
                            && let Some(entry) = self.timeline.get(at)
                        {
                            self.row_motions
                                .start(RowKey::of(&entry.delivery), Motion::Arrive);
                        }
                        if self.composer.read(cx).has_mentions()
                            && let Some(speaker) =
                                self.timeline.get(at).and_then(Entry::mention_target)
                        {
                            self.composer.update(cx, |composer, cx| {
                                composer.push_recent_speaker(speaker, MAX_MEMBERS, cx)
                            });
                        }
                    }
                    _ => self.sync_recent_speakers(cx),
                }
                Some(change)
            }
            MessageEvent::Edited(message) => {
                replies = self
                    .timeline
                    .refresh_replies(&message.id, Some(&message), media);
                self.timeline.update(message, media)
            }
            MessageEvent::Deleted { id, .. } => {
                self.composer
                    .update(cx, |composer, cx| composer.stop_replying_to(&id, cx));
                replies = self.timeline.refresh_replies(&id, None, media);
                self.timeline.remove(&id)
            }
            MessageEvent::Reacted(event) => {
                let me = self.me.id.clone();
                self.timeline.react(&event.message_id, |reactions| {
                    event
                        .changes
                        .into_iter()
                        .map(|change| reactions.apply(change, &me))
                        .fold(false, |changed, this| changed | this)
                })
            }
        };
        // Each reply's index holds until the change to the original lands.
        for index in replies {
            self.apply_change(Change::Replaced(index), cx);
        }
        if let Some(change) = change {
            self.apply_change(change, cx);
            self.trim_history(cx);
        }
    }

    /// Makes the draft answer the message `id`, pinging its author unless
    /// it is ours or a webhook's.
    fn start_reply(&mut self, id: &api::MessageId, window: &mut Window, cx: &mut Context<Self>) {
        let Some(entry) = self
            .timeline
            .index_of(id)
            .and_then(|index| self.timeline.get(index))
        else {
            return;
        };
        let can_mention = entry.author.id != self.me.id && !entry.by_webhook;
        let replying = Replying {
            id: id.clone(),
            author: entry.author.name.clone(),
            mention: can_mention.then_some(true),
        };
        self.composer
            .update(cx, |composer, cx| composer.reply_to(replying, window, cx));
    }

    /// Opens message `id` for editing, closes any other edit dialogs.
    fn start_edit(&mut self, id: &MessageId, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(editing) = self.editing.as_ref().filter(|editing| editing.id == *id) {
            let editor = editing.editor.clone();
            return editor.update(cx, |editor, cx| editor.focus(window, cx));
        }
        let Some(entry) = self
            .timeline
            .index_of(id)
            .and_then(|at| self.timeline.get(at))
        else {
            return;
        };
        let draft = InputContent::new(entry.source_text.to_string());
        self.stop_editing();
        let editor = cx.new(|cx| MessageEditor::new(draft, window, cx));
        let events = cx.subscribe_in(
            &editor,
            window,
            |this, _, event: &EditorEvent, window, cx| match event {
                EditorEvent::Save => this.save_edit(window, cx),
                EditorEvent::Cancel => this.finish_editing(window, cx),
                EditorEvent::Changed => this.remeasure_editing(),
            },
        );
        self.editing = Some(Editing {
            id: id.clone(),
            editor,
            _saving: None,
            _events: events,
        });
        self.remeasure_editing();
        self.refresh_rows(cx);
    }

    /// Closes the edit and puts the cursor back in the composer.
    fn finish_editing(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.stop_editing();
        self.refresh_rows(cx);
        self.composer
            .update(cx, |composer, cx| composer.focus(window, cx));
    }

    fn stop_editing(&mut self) {
        self.remeasure_editing();
        self.editing = None;
    }

    /// The editor grows with its text, and the list keeps each row's height.
    fn remeasure_editing(&self) {
        let editing = self.editing.as_ref();
        if let Some(at) = editing.and_then(|editing| self.timeline.index_of(&editing.id)) {
            self.remeasure_scroller(at..at + 1);
        }
    }

    /// Sends the edit, keeping the editor open until the server takes it.
    /// As in Fluxer, emptying a message with only text asks to delete it.
    fn save_edit(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(editing) = &self.editing else {
            return;
        };
        let (id, editor) = (editing.id.clone(), editing.editor.clone());
        let text = editor.read(cx).text(cx);
        let text = text.trim();
        let Some(entry) = self
            .timeline
            .index_of(&id)
            .and_then(|at| self.timeline.get(at))
        else {
            return;
        };
        if text.is_empty() && entry.attachments.is_empty() && entry.embeds.is_empty() {
            return cx.emit(DeleteRequested {
                message: id,
                error: None,
            });
        }
        if text.is_empty() || text == entry.source_text.as_ref() {
            return self.finish_editing(window, cx);
        }
        editor.update(cx, |editor, cx| editor.set_saving(cx));
        let (session, channel, text) =
            (self.session.clone(), self.channel.clone(), text.to_owned());
        let request = {
            let id = id.clone();
            async move { session.edit_message(&channel, &id, &text).await }
        };
        let saving = spawn_request(
            window,
            cx,
            request,
            move |this, result, window, cx| match result {
                Ok(message) => {
                    if this
                        .editing
                        .as_ref()
                        .is_some_and(|editing| editing.id == id)
                    {
                        this.finish_editing(window, cx);
                    }
                    this.apply_live(MessageEvent::Edited(message), cx);
                }
                Err(error) => {
                    editor.update(cx, |editor, cx| editor.fail(error.to_string().into(), cx))
                }
            },
        );
        if let Some(editing) = &mut self.editing {
            editing._saving = Some(saving);
        }
    }

    /// Whether we may delete the message at `entry`: ours, or anyone's in a
    /// guild channel where we have Manage Messages.
    fn can_delete(&self, entry: &Entry, cx: &App) -> bool {
        entry.author.id == self.me.id
            || self
                .permissions
                .as_ref()
                .is_some_and(|permissions| permissions.can(MANAGE_MESSAGES, cx))
    }

    /// Asks to confirm deleting message `id`, or deletes it at once when
    /// `skip_confirm`, as Shift does in Fluxer. A failure then asks after all,
    /// saying why.
    fn request_delete(&mut self, id: &MessageId, skip_confirm: bool, cx: &mut Context<Self>) {
        let message = id.clone();
        if !skip_confirm {
            return cx.emit(DeleteRequested {
                message,
                error: None,
            });
        }
        let deleting = self.delete(id, cx);
        cx.spawn(async move |this, cx| {
            if let Err(error) = deleting.await {
                this.update(cx, |_, cx| {
                    cx.emit(DeleteRequested {
                        message,
                        error: Some(error.to_string().into()),
                    })
                })
                .ok();
            }
        })
        .detach();
    }

    /// Deletes message `id`, and takes it out once the server has rather than
    /// waiting for the gateway to say so.
    pub fn delete(&self, id: &MessageId, cx: &mut Context<Self>) -> Task<api::Result<()>> {
        let (session, channel, id) = (self.session.clone(), self.channel.clone(), id.clone());
        let request = {
            let (channel, id) = (channel.clone(), id.clone());
            RUNTIME.spawn(async move { session.delete_message(&channel, &id).await })
        };
        cx.spawn(async move |this, cx| {
            let result = request.await.unwrap_or_else(|error| Err(error.into()));
            if result.is_ok() {
                this.update(cx, |this, cx| {
                    this.apply_live(
                        MessageEvent::Deleted {
                            id,
                            channel_id: channel,
                        },
                        cx,
                    )
                })
                .ok();
            }
            result
        })
    }

    /// Message `id` as a confirmation shows it, or `None` once it is gone.
    pub fn preview(&self, id: &MessageId) -> Option<AnyElement> {
        let entry = self.timeline.get(self.timeline.index_of(id)?)?;
        Some(MessageRow::new(entry, false).into_any_element())
    }

    /// Scrolls to the message `id` and highlights it,
    /// fetches the messages around it when it isn't loaded.
    fn jump_to(&mut self, id: &api::MessageId, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(index) = self.timeline.index_of(id) {
            self._fetching_jump = None;
            return self.reveal(index, id, window, cx);
        }
        let (session, channel, around) = (self.session.clone(), self.channel.clone(), id.clone());
        let id = id.clone();
        let request = async move {
            session
                .messages(&channel, MessagePage::Around(&around), PAGE_SIZE)
                .await
        };
        self._fetching_jump = Some(spawn_request(
            window,
            cx,
            request,
            move |this, page, window, cx| this.land_jump(&id, page, window, cx),
        ));
    }

    /// Swaps what is loaded for `page`, fetched around `id`, and jumps to
    /// it. Nothing changes when the fetch failed or `id` is gone.
    fn land_jump(
        &mut self,
        id: &api::MessageId,
        page: api::Result<Vec<api::Message>>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self._fetching_jump = None;
        let Ok(page) = page else { return };
        let Some(older) = page.iter().position(|message| message.id == *id) else {
            return;
        };
        // Scrolling may have loaded it while the page was on its way.
        if let Some(index) = self.timeline.index_of(id) {
            return self.reveal(index, id, window, cx);
        }
        self.acknowledge(&page, cx);
        self.timeline.restart(page, self.session.media());
        self.sync_recent_speakers(cx);
        self.animated_rows.borrow_mut().clear();
        self._catching_up = None;
        // The server fills the older half when there is enough history:
        // `limit / 2` newer, the rest older.
        self.history = if older < PAGE_SIZE - 1 - PAGE_SIZE / 2 {
            History::Complete
        } else {
            History::Idle
        };
        // Newer pages load as the reader scrolls down, or all at once
        // through "Jump to latest".
        self.newer = History::Idle;
        self.live_during_fetch = false;
        self.scroller.reset(self.timeline.len());
        self.scroller.set_follow_mode(FollowMode::Normal);
        self.set_scrolled_up(true, cx);
        self.sync_history_pill(cx);
        if let Some(index) = self.timeline.index_of(id) {
            self.reveal(index, id, window, cx);
        }
        cx.notify();
    }

    /// Scrolls to the loaded message `id` at `index` and marks it a moment.
    fn reveal(
        &mut self,
        index: usize,
        id: &api::MessageId,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let view = self.scroller.viewport_bounds();
        match reveal_step(view, self.scroller.bounds_for_item(index)) {
            Reveal::Stay => {}
            Reveal::By(distance) => self.scroller.scroll_by(distance),
            Reveal::Unmeasured => {
                self.scroller.scroll_to(ListOffset {
                    item_ix: index,
                    offset_in_item: px(0.),
                });
                // A row drawn before (one just above the view) has its height
                // already, so settle it now, before any frame shows it at the
                // top.
                if let Some(row) = self.scroller.bounds_for_item(index) {
                    self.scroller.scroll_by(settle_by(view, row));
                } else {
                    // One never drawn has no height yet. Wait for a frame to lay
                    // it out and measure them. The first callback runs before
                    // that frame, so wait for the second.
                    let scroller = self.scroller.clone();
                    window.on_next_frame(move |window, _| {
                        window.on_next_frame(move |window, _| {
                            if let Some(row) = scroller.bounds_for_item(index) {
                                scroller.scroll_by(settle_by(scroller.viewport_bounds(), row));
                                window.refresh();
                            }
                        });
                        window.refresh();
                    });
                }
            }
        }
        let clear = cx.spawn(async move |this, cx| {
            cx.background_executor().timer(JUMP_HIGHLIGHT).await;
            this.update(cx, |this, cx| {
                this.jumped = None;
                this.refresh_rows(cx);
            })
            .ok();
        });
        self.jumped = Some((id.clone(), clear));
        self.refresh_rows(cx);
    }

    /// Redraws the rows, including the animated ones that render on their
    /// own, after which message is marked changed.
    fn refresh_rows(&mut self, cx: &mut Context<Self>) {
        for row in self.animated_rows.borrow().values() {
            row.update(cx, |_, cx| cx.notify());
        }
        cx.notify();
    }

    fn apply_change(&mut self, change: Change, cx: &mut Context<Self>) {
        // Pure tail inserts never shift any existing row index, so avoid an
        // O(timeline) rescan of `animated_rows` on every incoming message.
        if !matches!(change, Change::Inserted(at) if at + 1 == self.timeline.len()) {
            self.sync_animated_rows(cx);
        }
        // Splicing remeasures the neighbours, whose grouping may change, and
        // keeps the list pinned to the bottom when it was there.
        match change {
            Change::Inserted(at) => self.splice_scroller(at..at, 1),
            Change::Replaced(at) => self.remeasure_scroller(at..at + 1),
            Change::Removed(at) => self.splice_scroller(at..at + 1, 0),
        }
        cx.notify();
    }

    /// Keeps cached `AnimatedMessageRow` indices in sync with `self.timeline`
    /// and drops entries that were removed or stopped animating.
    fn sync_animated_rows(&self, cx: &mut App) {
        let mut animated = self.animated_rows.borrow_mut();
        if animated.is_empty() {
            return;
        }
        let mut live_indices = HashMap::with_capacity(animated.len());
        for index in 0..self.timeline.len() {
            if let Some(entry) = self.timeline.get(index)
                && entry.animates()
            {
                let key = RowKey::of(&entry.delivery);
                if animated.contains_key(&key) {
                    live_indices.insert(key, index);
                }
            }
        }
        animated.retain(|key, row| {
            let Some(&index) = live_indices.get(key) else {
                return false;
            };
            row.update(cx, |row, _| row.set_index(index));
            true
        });
    }

    /// Shows the loading pill only while older history is on its way and the
    /// oldest row is in view, which prefetching ahead makes rare.
    fn sync_history_pill(&self, cx: &mut App) {
        let shown = matches!(self.history, History::Loading { .. })
            && !self.timeline.is_empty()
            && self.scroller.logical_scroll_top().item_ix == 0;
        self.history_pill
            .update(cx, |pill, cx| pill.set_shown(shown, cx));
    }

    fn set_scrolled_up(&mut self, up: bool, cx: &mut App) {
        if up != self.scrolled_up {
            self.scrolled_up = up;
            self.jump_button.update(cx, |btn, cx| btn.set_shown(up, cx));
        }
    }

    fn on_scrolled(&mut self, cx: &mut Context<Self>) {
        let top = self.scroller.logical_scroll_top().item_ix;
        // Check each end on its own: a window fetched around a jump can be
        // short enough to be near both, and the older end may have nothing
        // left to load.
        if top < PREFETCH_ROWS {
            self.load_older(cx);
        }
        if top + PREFETCH_ROWS + PAGE_SIZE >= self.timeline.len()
            || self.scroller.is_following_tail()
        {
            self.load_newer(cx);
        }
        self.sync_history_pill(cx);
        // Only update the isolated `JumpButton` leaf entity so crossing the
        // bottom threshold never re-renders `ChannelView`.
        let up = !matches!(self.newer, History::Complete) || self.is_scrolled_up();
        self.set_scrolled_up(up, cx);
    }

    fn is_scrolled_up(&self) -> bool {
        let max = self.scroller.max_offset_for_scrollbar().y;
        if max <= px(0.) || self.scroller.is_following_tail() {
            return false;
        }
        if self.scroller.is_scrolled_to_end().unwrap_or(false) {
            return false;
        }
        // `is_scrolled_to_end` returns `None` while any off-screen row is
        // unmeasured, so compare against the measured scroll extent too.
        -self.scroller.scroll_px_offset_for_scrollbar().y < max - px(2.)
    }

    /// Same check without reading the pixel scroll offset, so `gpui-fast`
    /// keeps its GPU scroll layer active while rendering `ChannelView`.
    fn is_scrolled_up_for_render(&self) -> bool {
        self.scroller.max_offset_for_scrollbar().y > px(0.)
            && !self.scroller.is_following_tail()
            && !self.scroller.is_scrolled_to_end().unwrap_or(false)
    }

    fn scroll_to_end(&mut self, cx: &mut Context<Self>) {
        if !matches!(self.newer, History::Complete) {
            self.newer = History::Complete;
            self.history = History::Idle;
            self.timeline.restart(Vec::new(), self.session.media());
            self.animated_rows.borrow_mut().clear();
            self.scroller.reset(self.timeline.len());
            self.load_older(cx);
        }
        self.scroller.set_follow_mode(FollowMode::Tail);
        self.scroller.scroll_to_end();
        self.set_scrolled_up(false, cx);
        cx.notify();
    }

    fn splice_scroller(&self, old_range: Range<usize>, count: usize) {
        if old_range.start > old_range.end || old_range.end > self.scroller.item_count() {
            return;
        }
        let neighbor = old_range.start.checked_sub(1);
        self.scroller.splice(old_range, count);
        // The last row carries `pb_4()`, so remeasure the new last row and the
        // survivor next to the splice when "last" may have flipped.
        if let Some(last) = self.scroller.item_count().checked_sub(1) {
            self.scroller.remeasure_items(last..last + 1);
            if let Some(neighbor) = neighbor.filter(|neighbor| *neighbor != last) {
                self.scroller.remeasure_items(neighbor..neighbor + 1);
            }
        }
    }

    fn remeasure_scroller(&self, range: Range<usize>) {
        if range.start <= range.end && range.end <= self.scroller.item_count() {
            self.scroller.remeasure_items(range);
        }
    }

    fn relabel(&mut self, roles: &Entity<GuildRoles>, cx: &mut Context<Self>) {
        let roles = roles.read(cx).roles().clone();
        let changed = self.timeline.set_roles(roles);
        if !changed.is_empty() {
            self.sync_animated_rows(cx);
            for index in changed {
                self.remeasure_scroller(index..index + 1);
            }
        }
        self.refresh_rows(cx);
    }

    fn render_messages(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        if self.timeline.is_empty() {
            return self.render_empty(cx);
        }
        let view = cx.entity();
        let item_count = self.timeline.len();
        let message_list = list(self.scroller.clone(), move |index, window, cx| {
            let (welcome, divider, row, pose) = {
                let this = view.read(cx);
                let Some(entry) = this.timeline.get(index) else {
                    return div().into_any_element();
                };
                let pose = this
                    .row_motions
                    .pose(&RowKey::of(&entry.delivery), window, cx);
                let welcome = (index == 0 && matches!(this.history, History::Complete))
                    .then(|| ChannelWelcome::new(this.name.clone(), this.kind));
                let divider = this
                    .timeline
                    .starts_day(index)
                    .then(|| DayDivider::new(day_label(entry.day)));
                let row = if entry.animates() {
                    let key = RowKey::of(&entry.delivery);
                    let existing = this.animated_rows.borrow().get(&key).cloned();
                    match existing {
                        Some(entity) => Ok(entity.into_any_element()),
                        None => Err(key),
                    }
                } else {
                    let view = view.clone();
                    let scope = HoverScope::new(
                        ElementId::Name(entry.group.clone()),
                        move |hovered, on_hover, window, cx| {
                            let this = view.read(cx);
                            let Some(entry) = this.timeline.get(index) else {
                                return Empty.into_any_element();
                            };
                            let pose =
                                this.row_motions
                                    .pose(&RowKey::of(&entry.delivery), window, cx);
                            build_message_row(this, &view, entry, index, cx)
                                .pose(pose)
                                .highlighted(hovered)
                                .on_hover(on_hover)
                                .into_any_element()
                        },
                    );
                    Ok(scope.into_any_element())
                };
                (welcome, divider, row, pose)
            };
            let row = match row {
                Ok(element) => element,
                Err(key) => {
                    let channel = view.downgrade();
                    let entity = cx.new(|_| AnimatedMessageRow {
                        channel,
                        index,
                        playing: false,
                        hovered: false,
                        hover_delay: None,
                    });
                    let this = view.read(cx);
                    let mut animated = this.animated_rows.borrow_mut();
                    animated.insert(key.clone(), entity.clone());
                    const MAX_ANIMATED_ROWS: usize = 64;
                    // Evict the row furthest from the currently rendered `index`
                    // directly — never borrow `this.scroller` inside the `list`
                    // item callback while `gpui-fast` holds a mutable borrow on it.
                    if animated.len() > MAX_ANIMATED_ROWS
                        && let Some(evict_key) = animated
                            .iter()
                            .filter(|(k, _)| **k != key)
                            .max_by_key(|(_, row)| row.read(cx).index.abs_diff(index))
                            .map(|(k, _)| k.clone())
                    {
                        animated.remove(&evict_key);
                    }
                    entity.into_any_element()
                }
            };
            v_flex()
                .w_full()
                .when(index + 1 == item_count, |this| this.pb_4())
                .children(welcome)
                .children(divider)
                .child(if pose.arrive < 1. {
                    div()
                        .relative()
                        .top(px(8. * (1. - pose.arrive)))
                        .opacity(pose.arrive)
                        .child(row)
                        .into_any_element()
                } else {
                    row
                })
                .into_any_element()
        })
        .size_full()
        .min_h_0();

        let weak = cx.weak_entity();
        let channel_key = SharedString::from(self.channel.as_str().to_owned());
        let smooth = SmoothScroll::new(
            (ElementId::from(channel_key.clone()), "smooth"),
            &self.scroller,
            message_list,
        )
        .on_scroll(move |_, cx| {
            let _ = weak.update(cx, |this, cx| this.on_scrolled(cx));
        });

        // Query only tail/end state during `render()` (not the pixel offset)
        // so `gpui-fast` keeps its GPU scroll layer active, while deferring
        // the `JumpButton` notification out of `render()`.
        let scrolled_up =
            !matches!(self.newer, History::Complete) || self.is_scrolled_up_for_render();
        if scrolled_up != self.scrolled_up {
            let view = cx.weak_entity();
            cx.defer(move |cx| {
                let _ = view.update(cx, |this, cx| this.set_scrolled_up(scrolled_up, cx));
            });
        }

        div()
            .id((ElementId::from(channel_key.clone()), "messages"))
            .relative()
            .size_full()
            .min_h_0()
            .overflow_hidden()
            .child(
                div()
                    .id((ElementId::from(channel_key.clone()), "viewport"))
                    .role(Role::Log)
                    .size_full()
                    .min_h_0()
                    .min_w_0()
                    .child(smooth)
                    .vertical_scrollbar(&self.scroller),
            )
            // `List::prepaint` can resume tail-following after `render()` has
            // already run; reconcile on the next frame if it did.
            .when(scrolled_up, |this| {
                let scroller = self.scroller.clone();
                let view = cx.weak_entity();
                this.child(
                    canvas(
                        move |_, _, cx| {
                            if scroller.max_offset_for_scrollbar().y <= px(0.)
                                || scroller.is_following_tail()
                            {
                                let view = view.clone();
                                cx.defer(move |cx| {
                                    let _ = view.update(cx, |this, cx| this.on_scrolled(cx));
                                });
                            }
                        },
                        |_, _, _, _| {},
                    )
                    .size_0(),
                )
            })
            .child(self.jump_button.clone())
            .into_any_element()
    }

    fn render_empty(&self, cx: &mut Context<Self>) -> AnyElement {
        let content = match &self.history {
            History::Loading { .. } | History::Idle => Spinner::new().into_any_element(),
            History::Failed(error) => self.render_history_error(error.clone(), cx),
            History::Complete => {
                return v_flex()
                    .size_full()
                    .justify_end()
                    .pb_4()
                    .child(ChannelWelcome::new(self.name.clone(), self.kind))
                    .into_any_element();
            }
        };
        v_flex()
            .size_full()
            .items_center()
            .justify_center()
            .child(content)
            .into_any_element()
    }

    fn render_history_error(&self, error: SharedString, cx: &mut Context<Self>) -> AnyElement {
        h_flex()
            .gap_2()
            .text_sm()
            .text_color(Tokens::get(cx).danger)
            .child(error)
            .child(
                button::raised("retry-history", "Retry", cx)
                    .h(px(24.))
                    .px(px(9.))
                    .text_size(px(11.5))
                    .on_click(cx.listener(|this, _, _, cx| this.retry_history(cx))),
            )
            .into_any_element()
    }

    fn render_history_banner(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        if self.timeline.is_empty() {
            return None;
        }
        let error = match (&self.newer, &self.history) {
            (History::Failed(error), _) | (_, History::Failed(error)) => error,
            _ => return None,
        };
        let content = self.render_history_error(error.clone(), cx);
        Some(
            h_flex()
                .absolute()
                .top_2()
                .left_0()
                .right_0()
                .justify_center()
                .child(
                    div()
                        .occlude()
                        .px_3()
                        .py_1()
                        .rounded_full()
                        .bg(Tokens::get(cx).raised)
                        .shadow(Tokens::get(cx).float_shadow())
                        .text_color(Tokens::get(cx).ink_muted)
                        .child(content),
                )
                .into_any_element(),
        )
    }

    fn author_color(&self, user_id: &UserId, by_webhook: bool, cx: &App) -> Option<u32> {
        if by_webhook {
            return None;
        }

        let permissions = self.permissions.as_ref()?;
        let member_roles = permissions
            .directory
            .read(cx)
            .member_roles(&permissions.guild, user_id)?;

        permissions
            .roles
            .read(cx)
            .roles()
            .member_color(member_roles)
    }
}

/// How a jump scrolls to its message, from where the list last drew it.
#[derive(Debug, PartialEq)]
enum Reveal {
    /// It is in full view already, so the scroll stays put.
    Stay,
    /// Scrolling this far settles it.
    By(Pixels),
    /// It was never drawn, so its height is unknown.
    Unmeasured,
}

fn reveal_step(view: Bounds<Pixels>, row: Option<Bounds<Pixels>>) -> Reveal {
    match row {
        None => Reveal::Unmeasured,
        Some(row) if row.top() >= view.top() && row.bottom() <= view.bottom() => Reveal::Stay,
        Some(row) => Reveal::By(settle_by(view, row)),
    }
}

/// How far to scroll so `row` sits as Fluxer settles a jump: centred, but
/// never so high that the start of a tall message leaves the view.
fn settle_by(view: Bounds<Pixels>, row: Bounds<Pixels>) -> Pixels {
    let at = ((view.size.height - row.size.height) / 2.).max(REVEAL_PADDING);
    row.top() - view.top() - at
}

fn build_message_row(
    this: &ChannelView,
    view: &Entity<ChannelView>,
    entry: &super::timeline::Entry,
    index: usize,
    cx: &App,
) -> MessageRow {
    let continues_group = this.timeline.continues_group(index);
    let image_view = view.downgrade();
    let sent = match &entry.delivery {
        Delivery::Sent(id) => Some(id),
        Delivery::Sending(_) | Delivery::Failed { .. } => None,
    };
    let replying_to = this.composer.read(cx).replying_to();
    let jumped = this.jumped.as_ref().map(|(id, _)| id);
    let targeted = sent.is_some_and(|id| replying_to == Some(id) || jumped == Some(id));
    let mut row = MessageRow::new(entry, continues_group)
        .custom_emoji(this.session.media().clone(), this.emotes.clone())
        .mentioned(entry.mentions(&this.me.id))
        .targeted(targeted)
        .on_image_preview(move |preview, cx| {
            image_view.update(cx, |_, cx| cx.emit(preview)).ok();
        })
        .author_color(this.author_color(&entry.author.id, entry.by_webhook, cx));
    if !entry.by_webhook {
        row = row.on_profile(emit_from(view.downgrade()));
    }
    if let Some(id) = sent {
        let (toggle_view, pick_view) = (view.downgrade(), view.downgrade());
        let (toggle_id, pick_id) = (id.clone(), id.clone());
        let actions = ReactActions::new(
            move |emoji, window, cx| {
                toggle_view
                    .update(cx, |this, cx| {
                        this.toggle_reaction(&toggle_id, emoji, window, cx)
                    })
                    .ok();
            },
            move |beside, _, cx| {
                let message = pick_id.clone();
                pick_view
                    .update(cx, |_, cx| {
                        cx.emit(ReactionPickRequested {
                            message: Some(message),
                            beside,
                        })
                    })
                    .ok();
            },
        );
        if this.can_delete(entry, cx) {
            let (delete_view, delete_id) = (view.clone(), id.clone());
            row = row.on_delete(move |skip_confirm, _, cx| {
                delete_view.update(cx, |this, cx| {
                    this.request_delete(&delete_id, skip_confirm, cx)
                });
            });
        }
        if entry.author.id == this.me.id && entry.user_message {
            let (edit_view, edit_id) = (view.clone(), id.clone());
            row = row.on_edit(move |window, cx| {
                edit_view.update(cx, |this, cx| this.start_edit(&edit_id, window, cx));
            });
            if let Some(editing) = this.editing.as_ref().filter(|editing| editing.id == *id) {
                row = row.editor(editing.editor.clone());
            }
        }
        let (view, id) = (view.clone(), id.clone());
        row = row.reacting(actions).on_reply(move |window, cx| {
            view.update(cx, |this, cx| this.start_reply(&id, window, cx));
        });
    }
    if let Some(reply) = &entry.reply {
        let (view, id) = (view.clone(), reply.id.clone());
        row = row.on_jump(move |_, window, cx| {
            view.update(cx, |this, cx| this.jump_to(&id, window, cx));
        });
    }
    if let Delivery::Failed { nonce, .. } = &entry.delivery {
        let (view, nonce) = (view.clone(), nonce.clone());
        row = row.on_retry(move |_, _, cx| {
            view.update(cx, |this, cx| this.retry_send(&nonce, cx));
        });
    }
    row
}

impl Render for ChannelView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        v_flex()
            .size_full()
            .min_w_0()
            .on_drop(cx.listener(|this, dropped: &ExternalPaths, window, cx| {
                let at = window.mouse_position();
                let paths = dropped.paths().to_vec();
                this.composer.update(cx, |composer, cx| {
                    composer.drop_files(paths, at, window, cx)
                });
            }))
            .child(
                div()
                    .relative()
                    .flex_1()
                    .min_h_0()
                    .drag_over::<ExternalPaths>(|style, _, _, _| style.opacity(0.6))
                    .child(self.render_messages(window, cx))
                    .children(self.render_history_banner(cx))
                    .child(self.history_pill.clone()),
            )
            .child(self.composer.clone())
    }
}

#[cfg(test)]
mod tests {
    use std::cell::Cell;
    use std::path::Path;
    use std::rc::Rc;

    use gpui_kit::assets::IconName;
    use gpui_kit::{
        Bounds, Context, FollowMode, InteractiveElement as _, IntoElement, ListAlignment,
        ListState, Modifiers, MouseButton, ParentElement as _, Render,
        StatefulInteractiveElement as _, Styled as _, TestAppContext, Window, div, list, point, px,
        rems, size,
    };

    use super::{ChannelView, Delivery, Reveal, reveal_step};
    use crate::design::button;

    impl ChannelView {
        pub(in crate::components::chat) fn submit_for_test(
            &self,
            text: &str,
            path: Option<&Path>,
            window: &mut Window,
            cx: &mut Context<Self>,
        ) -> anyhow::Result<()> {
            self.composer.update(cx, |composer, cx| {
                composer.submit_for_test(text, path, window, cx)
            })
        }

        pub(in crate::components::chat) fn deliveries_for_test(&self) -> Vec<&'static str> {
            (0..)
                .map_while(|index| self.timeline.get(index))
                .map(|entry| match entry.delivery {
                    Delivery::Sent(_) => "sent",
                    Delivery::Sending(_) => "sending",
                    Delivery::Failed { .. } => "failed",
                })
                .collect()
        }

        pub(in crate::components::chat) fn retry_for_test(
            &mut self,
            index: usize,
            cx: &mut Context<Self>,
        ) {
            let Some(Delivery::Failed { nonce, .. }) =
                self.timeline.get(index).map(|row| &row.delivery)
            else {
                panic!("expected failed message at row {index}");
            };
            self.retry_send(&nonce.clone(), cx);
        }
    }

    #[test]
    fn a_jump_leaves_a_message_in_full_view_and_settles_one_that_is_not() {
        let view = Bounds::new(point(px(0.), px(100.)), size(px(800.), px(600.)));
        let row = |top: f32, height: f32| {
            Some(Bounds::new(
                point(px(16.), px(top)),
                size(px(700.), px(height)),
            ))
        };
        assert_eq!(reveal_step(view, row(300., 80.)), Reveal::Stay);
        // Cut off at the bottom: brought up to sit centred, 260px down.
        assert_eq!(
            reveal_step(view, row(650., 80.)),
            Reveal::By(px(650. - 100. - 260.))
        );
        // Taller than the view: its start stays in sight, just under the top.
        assert_eq!(
            reveal_step(view, row(150., 900.)),
            Reveal::By(px(150. - 100. - 16.))
        );
        assert_eq!(reveal_step(view, None), Reveal::Unmeasured);
    }

    struct JumpButtonOverlay {
        underneath_clicks: Rc<Cell<usize>>,
        jump_clicks: Rc<Cell<usize>>,
    }

    impl Render for JumpButtonOverlay {
        fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
            let underneath = self.underneath_clicks.clone();
            let jump = self.jump_clicks.clone();
            div()
                .relative()
                .w(px(300.))
                .h(px(200.))
                .child(
                    div()
                        .id("underneath")
                        .size_full()
                        .on_click(move |_, _, _| underneath.set(underneath.get() + 1)),
                )
                .child(
                    div()
                        .absolute()
                        .left_0()
                        .right_0()
                        .bottom(rems(1.))
                        .flex()
                        .justify_center()
                        .child(
                            div().occlude().child(
                                button::icon_tile("jump-to-latest", IconName::ArrowDown, cx)
                                    .on_click(move |_, _, _| jump.set(jump.get() + 1)),
                            ),
                        ),
                )
        }
    }

    #[gpui_kit::test]
    fn clicking_jump_button_does_not_click_through_to_messages_below(cx: &mut TestAppContext) {
        cx.update(|cx| {
            gpui_kit::init(cx);
            crate::settings::AppSettings::default().install(cx);
        });
        let underneath_clicks = Rc::new(Cell::new(0));
        let jump_clicks = Rc::new(Cell::new(0));
        let (_, cx) = cx.add_window_view({
            let underneath_clicks = underneath_clicks.clone();
            let jump_clicks = jump_clicks.clone();
            move |_, _| JumpButtonOverlay {
                underneath_clicks,
                jump_clicks,
            }
        });
        cx.update(|window, cx| {
            window.draw(cx).clear(cx);
        });

        // Click directly on the centered button near the bottom (x=150, y=170).
        let on_button = point(px(150.), px(170.));
        cx.simulate_mouse_down(on_button, MouseButton::Left, Modifiers::default());
        cx.simulate_mouse_up(on_button, MouseButton::Left, Modifiers::default());
        assert_eq!(jump_clicks.get(), 1);
        assert_eq!(underneath_clicks.get(), 0);

        // Clicking beside the button still reaches the message viewport below.
        let beside_button = point(px(20.), px(170.));
        cx.simulate_mouse_down(beside_button, MouseButton::Left, Modifiers::default());
        cx.simulate_mouse_up(beside_button, MouseButton::Left, Modifiers::default());
        assert_eq!(jump_clicks.get(), 1);
        assert_eq!(underneath_clicks.get(), 1);
    }

    struct TailList {
        scroller: ListState,
    }

    impl Render for TailList {
        fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
            div().w(px(200.)).h(px(100.)).child(
                list(self.scroller.clone(), |_, _, _| {
                    div().w_full().h(px(40.)).into_any_element()
                })
                .size_full(),
            )
        }
    }

    #[gpui_kit::test]
    fn scrollbar_drag_to_bottom_resumes_tail_follow_even_with_unmeasured_rows(
        cx: &mut TestAppContext,
    ) {
        let scroller = ListState::new(50, ListAlignment::Top, px(0.));
        scroller.set_follow_mode(FollowMode::Tail);
        let (_, cx) = cx.add_window_view({
            let scroller = scroller.clone();
            move |_, _| TailList { scroller }
        });
        cx.update(|window, cx| {
            window.draw(cx).clear(cx);
            assert!(scroller.is_following_tail());
            // Scroll away from the bottom (like dragging the scrollbar up).
            let max = scroller.max_offset_for_scrollbar().y;
            assert!(max > px(0.));
            scroller.set_offset_from_scrollbar(point(px(0.), -(max - px(80.))));
            window.draw(cx).clear(cx);
            assert!(!scroller.is_following_tail());
            // Older rows above remain unmeasured, so `is_scrolled_to_end` is `None`.
            assert_eq!(scroller.is_scrolled_to_end(), None);

            // Dragging back to the bottom resumes tail follow immediately.
            let max = scroller.max_offset_for_scrollbar().y;
            scroller.set_offset_from_scrollbar(point(px(0.), -max));
            assert!(scroller.is_following_tail());
        });
    }
}
