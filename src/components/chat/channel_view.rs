use std::ops::Range;
use std::time::Duration;

use gpui_kit::assets::IconName;
use gpui_kit::base::motion::{Transition, transition};
use gpui_kit::component::{
    ActiveTheme as _, Sizable as _,
    button::{Button, ButtonVariants as _},
    h_flex,
    scroll::ScrollableElement as _,
    spinner::Spinner,
    v_flex,
};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use super::channel_welcome::ChannelWelcome;
use super::composer::{Composer, Submit};
use super::day_divider::DayDivider;
use super::mention_completion::MentionCompletion;
use super::message_row::MessageRow;
use super::picture_frame::ImagePreview;
use super::send_queue::{Nonce, Pending, SendFinished, SendQueue};
use super::timeline::{Author, Change, Delivery, Timeline, day_label};
use crate::api::{
    self, AttachmentLimits, ChannelId, MemberSearch, MembersChunk, MessageEvent, Session,
};
use crate::components::channel_list::ChannelSelected;
use crate::components::context_menu::UserMenu;
use crate::components::profile_trigger::{ProfileRequested, emit_from};
use crate::components::smooth_scroll::SmoothScroll;
use crate::design::tokens::Tokens;
use crate::guild_roles::GuildRoles;
use crate::image_lru::ImageLru;
use crate::prefetch;

pub const PAGE_SIZE: usize = 50;
const PREFETCH_ROWS: usize = 15;
const LIST_OVERDRAW: Pixels = px(400.);
const JUMP_BUTTON_TRANSITION: Duration = Duration::from_millis(200);

pub struct ChannelView {
    session: Session,
    sends: Entity<SendQueue>,
    channel: ChannelId,
    name: SharedString,
    me: Author,
    timeline: Timeline,
    scroller: ListState,
    scrolled_up: bool,
    composer: Entity<Composer>,
    history: History,
    hovered: Option<usize>,
    images: Entity<ImageLru>,
    _catching_up: Option<Task<()>>,
    _subscriptions: [Subscription; 2],
    _roles_loaded: Option<Subscription>,
}

/// The newest page of a channel's messages, oldest first.
pub type NewestPage = prefetch::Pending<Vec<api::Message>>;

/// Fetches a channel's newest page.
pub fn newest_page(session: &Session, channel: &ChannelId) -> NewestPage {
    let (session, channel) = (session.clone(), channel.clone());
    prefetch::request(async move { session.messages(&channel, None, PAGE_SIZE).await })
}

impl EventEmitter<ImagePreview> for ChannelView {}

impl EventEmitter<ProfileRequested> for ChannelView {}

enum History {
    Idle,
    Loading { _request: Task<()> },
    Complete,
    Failed(SharedString),
}

impl ChannelView {
    pub fn channel_id(&self) -> &ChannelId {
        &self.channel
    }

    pub fn name(&self) -> &SharedString {
        &self.name
    }

    #[expect(
        clippy::too_many_arguments,
        reason = "TODO: Fragment ChannelView structure to avoid too_many_arguments."
    )]
    pub(in crate::components) fn new(
        sends: Entity<SendQueue>,
        me: Author,
        channel: &ChannelSelected,
        images: Entity<ImageLru>,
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
        let composer =
            cx.new(|cx| Composer::new(format!("Message #{}", channel.name), limits, window, cx));

        let subscriptions = [
            cx.subscribe(&composer, |this, _, submission: &Submit, cx| {
                this.send(submission.clone(), cx)
            }),
            cx.subscribe(&sends, |this, _, event: &SendFinished, cx| {
                this.send_finished(event, cx)
            }),
        ];

        let mut this = Self {
            session,
            sends,
            channel: channel.id.clone(),
            name: channel.name.clone(),
            me,
            timeline,
            scroller,
            scrolled_up: false,
            composer,
            history: History::Idle,
            hovered: None,
            images,
            _catching_up: None,
            _subscriptions: subscriptions,
            _roles_loaded: None,
        };
        this.load(newest, cx);
        this
    }

    pub fn in_guild(
        mut self,
        roles: Entity<GuildRoles>,
        search: MemberSearch,
        cx: &mut Context<Self>,
    ) -> Self {
        roles.update(cx, |roles, cx| roles.load(cx));
        let completion = cx.new(|cx| MentionCompletion::new(search, roles.clone(), cx));
        self.composer
            .update(cx, |composer, cx| composer.suggest_mentions(completion, cx));
        self.relabel(&roles, cx);
        self._roles_loaded = Some(cx.observe(&roles, |this, roles, cx| this.relabel(&roles, cx)));
        self
    }

    fn load_older(&mut self, cx: &mut Context<Self>) {
        if !matches!(self.history, History::Idle) {
            return;
        }
        let (session, channel) = (self.session.clone(), self.channel.clone());
        let before = self.timeline.oldest_id().cloned();
        let page = prefetch::request(async move {
            session.messages(&channel, before.as_ref(), PAGE_SIZE).await
        });
        self.load(page, cx);
    }

    fn load(&mut self, page: prefetch::Pending<Vec<api::Message>>, cx: &mut Context<Self>) {
        if let Some(request) = prefetch::deliver(self, page, cx, Self::take_page) {
            self.history = History::Loading { _request: request };
            cx.notify();
        }
    }

    fn take_page(&mut self, page: Result<Vec<api::Message>, SharedString>, cx: &mut Context<Self>) {
        self.history = match page {
            Ok(page) => {
                let complete = page.len() < PAGE_SIZE;
                self.acknowledge(&page, cx);
                let added = self.timeline.prepend(page, self.session.media());
                self.hovered = self.hovered.map(|index| index + added);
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
                for change in changes {
                    self.apply_change(change, cx);
                }
            }
            None => {
                // Too much was missed to fill in: start over from the newest.
                self.timeline.restart(page, media);
                self.hovered = None;
                self.history = if whole {
                    History::Complete
                } else {
                    History::Idle
                };
                let count = self.timeline.len();
                self.scroller.reset(count);
                self.scroller.set_follow_mode(FollowMode::Tail);
                cx.notify();
            }
        }
    }

    fn retry_history(&mut self, cx: &mut Context<Self>) {
        self.history = History::Idle;
        self.load_older(cx);
    }

    fn send(&mut self, submission: Submit, cx: &mut Context<Self>) {
        let send = Pending::new(submission);
        self.timeline.push_pending(self.me.clone(), &send);
        let at = self.scroller.item_count();
        self.splice_scroller(at..at, 1);
        self.scroller.set_follow_mode(FollowMode::Tail);
        self.scroller.scroll_to_end();
        self.sends
            .update(cx, |sends, cx| sends.enqueue(&self.channel, send, cx));
        cx.notify();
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
        let change = match &event.result {
            Ok(message) => {
                self.timeline
                    .confirm(&event.nonce, message.clone(), self.session.media())
            }
            Err(error) => self.timeline.fail(&event.nonce, error.clone()),
        };
        if let Some(change) = change {
            self.apply_change(change, cx);
        }
    }

    pub fn apply_live(&mut self, event: MessageEvent, cx: &mut Context<Self>) {
        if *event.channel_id() != self.channel {
            return;
        }
        let media = self.session.media();
        let change = match event {
            MessageEvent::Created(message) => Some(self.timeline.receive(message, media)),
            MessageEvent::Edited(message) => self.timeline.update(message, media),
            MessageEvent::Deleted { id, .. } => self.timeline.remove(&id),
        };
        if let Some(change) = change {
            self.apply_change(change, cx);
        }
    }

    fn apply_change(&mut self, change: Change, cx: &mut Context<Self>) {
        self.hovered = match (change, self.hovered) {
            (Change::Inserted(at), Some(hovered)) if at <= hovered => Some(hovered + 1),
            (Change::Removed(at), Some(hovered)) if at == hovered => None,
            (Change::Removed(at), Some(hovered)) if at < hovered => Some(hovered - 1),
            (_, hovered) => hovered,
        };
        // Splicing remeasures the neighbours, whose grouping may change, and
        // keeps the list pinned to the bottom when it was there.
        match change {
            Change::Inserted(at) => self.splice_scroller(at..at, 1),
            Change::Replaced(at) => self.remeasure_scroller(at..at + 1),
            Change::Removed(at) => self.splice_scroller(at..at + 1, 0),
        }
        cx.notify();
    }

    fn on_scrolled(&mut self, cx: &mut Context<Self>) {
        if self.scroller.logical_scroll_top().item_ix < PREFETCH_ROWS {
            self.load_older(cx);
        }
        // Only notify when the jump-to-latest button's visibility actually
        // flips; notifying on every smooth-scroll frame would force an extra
        // off-vsync draw immediately after each frame.
        let up = self.is_scrolled_up();
        if up != self.scrolled_up {
            self.scrolled_up = up;
            cx.notify();
        }
    }

    fn is_scrolled_up(&self) -> bool {
        self.scroller.max_offset_for_scrollbar().y > px(0.)
            && !self.scroller.is_following_tail()
            && !self.scroller.is_scrolled_to_end().unwrap_or(false)
    }

    fn scroll_to_end(&mut self, cx: &mut Context<Self>) {
        self.scroller.set_follow_mode(FollowMode::Tail);
        self.scroller.scroll_to_end();
        self.scrolled_up = false;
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
        for index in self.timeline.set_roles(roles) {
            self.apply_change(Change::Replaced(index), cx);
        }
    }

    pub fn members_found(&mut self, chunk: MembersChunk, cx: &mut Context<Self>) {
        let media = self.session.media();
        self.composer
            .update(cx, |composer, cx| composer.members_found(chunk, media, cx));
    }

    fn set_hovered(&mut self, index: usize, hovered: bool, cx: &mut Context<Self>) {
        let next = match (hovered, self.hovered) {
            (true, _) => Some(index),
            (false, Some(current)) if current == index => None,
            (false, current) => current,
        };
        if next != self.hovered {
            self.hovered = next;
            cx.notify();
        }
    }

    fn render_messages(&self, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        if self.timeline.is_empty() {
            return self.render_empty(cx);
        }
        let view = cx.entity();
        let images = self.images.clone();
        let on_profile = emit_from(cx.weak_entity());
        let item_count = self.timeline.len();
        let message_list = list(self.scroller.clone(), move |index, _, cx| {
            let this = view.read(cx);
            let Some(entry) = this.timeline.get(index) else {
                return div().into_any_element();
            };
            let continues_group = this.timeline.continues_group(index);
            let welcome = (index == 0 && matches!(this.history, History::Complete))
                .then(|| ChannelWelcome::new(this.name.clone()));
            let divider = this
                .timeline
                .starts_day(index)
                .then(|| DayDivider::new(day_label(entry.day)));
            // let callback refere to the view without keeping it alive
            let image_view = view.downgrade();
            let mut row = MessageRow::new(entry, continues_group, this.user_menu.clone())
                .mentioned(entry.mentions(&this.me.id))
                .on_image_preview(move |preview, cx| {
                    image_view.update(cx, |_, cx| cx.emit(preview)).ok();
                });
            if !entry.by_webhook {
                row = row.on_profile(on_profile.clone());
            }
            if entry.animates() {
                let view = view.clone();
                row = row
                    .playing(this.hovered == Some(index))
                    .on_hover(move |hovered, _, cx| {
                        view.update(cx, |this, cx| this.set_hovered(index, *hovered, cx));
                    });
            }
            if let Delivery::Failed { nonce, .. } = &entry.delivery {
                let (view, nonce) = (view.clone(), nonce.clone());
                row = row.on_retry(move |_, _, cx| {
                    view.update(cx, |this, cx| this.retry_send(&nonce, cx));
                });
            }
            // The list lays rows out in its prepaint, where the outer
            // `image_cache` isn't active, so each row carries the cache itself.
            image_cache(images.clone())
                .w_full()
                .when(index + 1 == item_count, |this| this.pb_4())
                .child(
                    v_flex()
                        .w_full()
                        .children(welcome)
                        .children(divider)
                        .child(row),
                )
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

        // Read the cached flag instead of querying `self.scroller` during
        // `render()`, so `gpui-fast` doesn't mark `ChannelView` as reading
        // scroll offsets and bypass its GPU scroll layer.
        let scrolled_up = self.scrolled_up;
        let jump_visibility = transition(
            (ElementId::from(channel_key.clone()), "jump-visibility"),
            if scrolled_up { 1. } else { 0. },
            Transition::new(JUMP_BUTTON_TRANSITION),
            window,
            cx,
        );
        let t = Tokens::get(cx);
        let (jump_bg, jump_ink, jump_shadow, pill_r) =
            (t.raised, t.ink, t.float_shadow(), t.radius(999.));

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
            .when(jump_visibility > 0., |this| {
                this.child(
                    div()
                        .absolute()
                        .left_0()
                        .right_0()
                        .bottom(rems(0.5 + jump_visibility * 0.5))
                        .flex()
                        .justify_center()
                        .opacity(jump_visibility)
                        .child(
                            Button::new((ElementId::from(channel_key), "jump-to-latest"))
                                .secondary()
                                .icon(IconName::ArrowDown)
                                .tooltip("Jump to latest")
                                .rounded(pill_r)
                                .bg(jump_bg)
                                .text_color(jump_ink)
                                .shadow(jump_shadow)
                                .on_click(cx.listener(|this, _, _, cx| this.scroll_to_end(cx))),
                        ),
                )
            })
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
                    .child(ChannelWelcome::new(self.name.clone()))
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
            .text_color(cx.theme().danger)
            .child(error)
            .child(
                Button::new("retry-history")
                    .ghost()
                    .xsmall()
                    .label("Retry")
                    .on_click(cx.listener(|this, _, _, cx| this.retry_history(cx))),
            )
            .into_any_element()
    }

    fn render_history_banner(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        if self.timeline.is_empty() {
            return None;
        }
        let content = match &self.history {
            History::Loading { .. } => h_flex()
                .gap_2()
                .text_xs()
                .child(Spinner::new().xsmall())
                .child("Loading older messages…")
                .into_any_element(),
            History::Failed(error) => self.render_history_error(error.clone(), cx),
            History::Idle | History::Complete => return None,
        };
        Some(
            h_flex()
                .absolute()
                .top_2()
                .left_0()
                .right_0()
                .justify_center()
                .child(
                    div()
                        .px_3()
                        .py_1()
                        .rounded(Tokens::get(cx).radius(999.))
                        .bg(Tokens::get(cx).raised)
                        .shadow(Tokens::get(cx).float_shadow())
                        .text_color(Tokens::get(cx).ink_muted)
                        .child(content),
                )
                .into_any_element(),
        )
    }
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
                    .children(self.render_history_banner(cx)),
            )
            .child(self.composer.clone())
    }
}

#[cfg(test)]
mod tests {
    use std::path::Path;

    use super::{ChannelView, Context, Delivery, Window};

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
}
