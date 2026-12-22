mod animated_row;
mod deleting;
mod history;
mod jump;
mod jump_button;
mod live;
mod message_list;
mod notices;
mod reacting;
mod row_key;
mod rows;
mod scroll;
mod sending;
#[cfg(test)]
mod tests;

use std::cell::RefCell;
use std::collections::HashMap;

use gpui_kit::component::v_flex;
use gpui_kit::*;

use self::animated_row::AnimatedMessageRow;
use self::history::History;
pub use self::history::{NewestPage, newest_page};
use self::jump_button::JumpButton;
use self::row_key::RowKey;
use super::channel_welcome::channel_label;
use super::composer::{Composer, ReplyEvent, Submit};
pub use super::composer::{LemonWish, Typed};
use super::history_pill::HistoryPill;
use super::image_preview::ImagePreview;
use super::mention_completion::{MentionCompletion, MentionContext};
use super::mention_query::MAX_MEMBERS;
use super::reaction_toggles::ReactionToggles;
use super::row_arrival::RowArrivals;
use super::row_gap::{Gone, RowGaps};
use super::row_motion::RowMotions;
use super::send_queue::{SendFinished, SendQueue};
use super::timeline::{Author, Row, Timeline};
use crate::channel_list::ChannelSelected;
use crate::members::guild_roles::{ChannelPermissions, GuildRoles};
use crate::members::member_directory::MemberRolesUpdated;
use crate::members::profile_trigger::ProfileRequested;
use fluxer_client::Session;
use fluxer_model::{AttachmentLimits, ChannelId, ChannelKind, MessageId, ReactionEmoji};

pub const PAGE_SIZE: usize = 50;
const LIST_OVERDRAW: Pixels = px(400.);

pub struct ChannelView {
    emotes: Option<Entity<crate::emoji::server_emotes::GuildEmotes>>,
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
    newer: History,
    live_during_fetch: bool,
    animated_rows: RefCell<HashMap<RowKey, Entity<AnimatedMessageRow>>>,
    row_motions: RowMotions<RowKey>,
    row_gaps: RowGaps<RowKey, Gone>,
    row_arrivals: RowArrivals<RowKey>,
    reaction_toggles: ReactionToggles,
    jumped: Option<(MessageId, Task<()>)>,
    _fetching_jump: Option<Task<()>>,
    permissions: Option<ChannelPermissions>,
    _catching_up: Option<Task<()>>,
    _subscriptions: [Subscription; 6],
    _roles_loaded: Option<Subscription>,
    _member_roles_updated: Option<Subscription>,
}

fn composer_placeholder(channel: &ChannelSelected) -> String {
    format!("Message {}", channel_label(&channel.name, channel.kind))
}

impl EventEmitter<ImagePreview> for ChannelView {}

impl EventEmitter<ProfileRequested> for ChannelView {}

impl EventEmitter<Typed> for ChannelView {}

impl EventEmitter<LemonWish> for ChannelView {}

pub struct ReactionPickRequested {
    pub message: Option<MessageId>,
    pub beside: Bounds<Pixels>,
}

impl EventEmitter<ReactionPickRequested> for ChannelView {}

pub struct DeleteRequested {
    pub message: MessageId,
    pub error: Option<SharedString>,
}

impl EventEmitter<DeleteRequested> for ChannelView {}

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

    pub fn channel_changed(&mut self, channel: &ChannelSelected, cx: &mut Context<Self>) {
        if (&self.name, self.kind) != (&channel.name, channel.kind) {
            self.name = channel.name.clone();
            self.kind = channel.kind;
            let placeholder = composer_placeholder(channel);
            self.composer
                .update(cx, |composer, cx| composer.set_placeholder(placeholder, cx));
            cx.notify();
        }
        if let Some(permissions) = &mut self.permissions
            && permissions.overwrites != channel.overwrites
        {
            permissions.overwrites = channel.overwrites.clone();
            self.composer.update(cx, |composer, cx| {
                composer.set_overwrites(channel.overwrites.clone(), cx);
            });
            cx.notify();
        }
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
        let weak = cx.weak_entity();
        let jump_button = cx.new(|_| JumpButton::new(&channel.id, weak));
        let history_pill = cx.new(|_| HistoryPill::new());
        let placeholder = composer_placeholder(channel);
        let composer = cx.new(|cx| Composer::new(placeholder, limits, window, cx));

        let subscriptions = [
            cx.subscribe(&composer, |this, _, submission: &Submit, cx| {
                this.send(submission.clone(), cx);
            }),
            cx.subscribe(&sends, |this, _, event: &SendFinished, cx| {
                this.send_finished(event, cx);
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
                cx.emit(LemonWish { lemon: wish.lemon });
            }),
        ];

        let mut this = Self {
            session,
            emotes: None,
            emotes_changed: None,
            sends,
            channel: channel.id,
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
            row_gaps: RowGaps::default(),
            row_arrivals: RowArrivals::default(),
            reaction_toggles: ReactionToggles::default(),
            jumped: None,
            _fetching_jump: None,
            permissions: None,
            _catching_up: None,
            _subscriptions: subscriptions,
            _roles_loaded: None,
            _member_roles_updated: None,
        };
        this.load(newest, cx);
        this
    }

    pub fn in_guild(mut self, mentions: MentionContext, cx: &mut Context<Self>) -> Self {
        self.permissions = Some(mentions.permissions.clone());
        let roles = mentions.permissions.roles.clone();
        let guild = mentions.permissions.guild;
        let directory = mentions.permissions.directory.clone();
        roles.update(cx, |roles, cx| roles.load(cx));
        let completion = cx.new(|cx| MentionCompletion::new(mentions, cx));
        self.composer
            .update(cx, |composer, cx| composer.suggest_mentions(completion, cx));
        self.sync_recent_speakers(cx);
        self.relabel(&roles, cx);
        self._roles_loaded = Some(cx.observe(&roles, |this, roles, cx| this.relabel(&roles, cx)));
        self._member_roles_updated = Some(cx.subscribe(
            &directory,
            move |this, _, event: &MemberRolesUpdated, cx| {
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
            composer.set_recent_speakers(speakers, cx);
        });
    }

    pub(crate) fn set_emotes(
        &mut self,
        emotes: Option<Entity<crate::emoji::server_emotes::GuildEmotes>>,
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

    pub(crate) fn emotes(&self) -> Option<Entity<crate::emoji::server_emotes::GuildEmotes>> {
        self.emotes.clone()
    }

    pub(crate) fn insert_emoji(
        &mut self,
        emoji: ReactionEmoji,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.composer
            .update(cx, |composer, cx| composer.insert_emoji(emoji, window, cx));
    }

    pub fn row(&self, id: &MessageId) -> Option<&Row> {
        self.timeline.get(self.timeline.index_of(id)?)
    }

    fn refresh_rows(&mut self, cx: &mut Context<Self>) {
        for row in self.animated_rows.borrow().values() {
            row.update(cx, |_, cx| cx.notify());
        }
        cx.notify();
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
}

impl Render for ChannelView {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        v_flex()
            .size_full()
            .min_w_0()
            .on_drop(cx.listener(|this, dropped: &ExternalPaths, window, cx| {
                let at = window.mouse_position();
                let paths = dropped.paths().to_vec();
                this.composer.update(cx, |composer, cx| {
                    composer.drop_files(paths, at, window, cx);
                });
            }))
            .child(
                div()
                    .relative()
                    .flex_1()
                    .min_h_0()
                    .drag_over::<ExternalPaths>(|style, _, _, _| style.opacity(0.6))
                    .child(self.render_messages(cx))
                    .children(self.render_history_banner(cx))
                    .child(self.history_pill.clone()),
            )
            .child(self.composer.clone())
    }
}
