use gpui_kit::component::message_scroller::{MessageScroller, MessageScrollerState};
use gpui_kit::component::{
    ActiveTheme as _, Sizable as _,
    button::{Button, ButtonVariants as _},
    h_flex,
    spinner::Spinner,
    v_flex,
};
use gpui_kit::*;

use super::composer::{Composer, Submit};
use super::mention_completion::MentionCompletion;
use super::message_row::MessageRow;
use super::picture_frame::ImagePreview;
use super::send_queue::{Nonce, Pending, SendFinished, SendQueue};
use super::timeline::{Author, Change, Delivery, Timeline};
use crate::api::{AttachmentLimits, ChannelId, MemberSearch, MembersChunk, MessageEvent, Session};
use crate::components::channel_list::ChannelSelected;
use crate::components::context_menu::UserMenu;
use crate::components::profile_trigger::{ProfileRequested, emit_from};
use crate::guild_roles::GuildRoles;
use crate::image_lru::ImageLru;
use crate::runtime::spawn_request;

const PAGE_SIZE: usize = 50;
const PREFETCH_ROWS: usize = 15;

pub struct ChannelView {
    session: Session,
    sends: Entity<SendQueue>,
    channel: ChannelId,
    name: SharedString,
    me: Author,
    timeline: Timeline,
    scroller: Entity<MessageScrollerState>,
    composer: Entity<Composer>,
    history: History,
    hovered: Option<usize>,
    images: Entity<ImageLru>,
    user_menu: UserMenu,
    _subscriptions: [Subscription; 3],
    _roles_loaded: Option<Subscription>,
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
        user_menu: UserMenu,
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
        let scroller = cx.new(|cx| MessageScrollerState::new(count, cx));
        let composer =
            cx.new(|cx| Composer::new(format!("Message #{}", channel.name), limits, window, cx));
        composer.update(cx, |composer, cx| composer.focus(window, cx));

        let subscriptions = [
            cx.subscribe(&composer, |this, _, submission: &Submit, cx| {
                this.send(submission.clone(), cx)
            }),
            cx.subscribe(&sends, |this, _, event: &SendFinished, cx| {
                this.send_finished(event, cx)
            }),
            // The scroller notifies on every scroll.
            cx.observe_in(&scroller, window, |this, scroller, window, cx| {
                if scroller.read(cx).logical_scroll_top().item_ix < PREFETCH_ROWS {
                    this.load_older(window, cx);
                }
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
            composer,
            history: History::Idle,
            hovered: None,
            images,
            user_menu,
            _subscriptions: subscriptions,
            _roles_loaded: None,
        };
        this.load_older(window, cx);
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

    fn load_older(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !matches!(self.history, History::Idle) {
            return;
        }
        let (session, channel) = (self.session.clone(), self.channel.clone());
        let before = self.timeline.oldest_id().cloned();
        let load = spawn_request(
            window,
            cx,
            async move { session.messages(&channel, before.as_ref(), PAGE_SIZE).await },
            |this, result, _, cx| {
                this.history = match result {
                    Ok(page) => {
                        let complete = page.len() < PAGE_SIZE;
                        let confirmed = this.sends.update(cx, |sends, _| {
                            page.iter()
                                .filter_map(|message| sends.acknowledge(message))
                                .collect::<Vec<_>>()
                        });
                        for nonce in confirmed {
                            if let Some(change) = this.timeline.remove_pending(&nonce) {
                                this.apply_change(change, cx);
                            }
                        }
                        let added = this.timeline.prepend(page, this.session.media());
                        this.hovered = this.hovered.map(|index| index + added);
                        this.scroller
                            .update(cx, |scroller, cx| scroller.prepend(added, cx));
                        if complete {
                            History::Complete
                        } else {
                            History::Idle
                        }
                    }
                    Err(error) => History::Failed(error.to_string().into()),
                };
                cx.notify();
            },
        );
        self.history = History::Loading { _request: load };
        cx.notify();
    }

    fn retry_history(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.history = History::Idle;
        self.load_older(window, cx);
    }

    fn send(&mut self, submission: Submit, cx: &mut Context<Self>) {
        let send = Pending::new(submission);
        self.timeline.push_pending(self.me.clone(), &send);
        self.scroller.update(cx, |scroller, cx| {
            scroller.append(1, cx);
            scroller.scroll_to_end(cx);
        });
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
        self.scroller.update(cx, |scroller, cx| match change {
            Change::Inserted(at) => scroller.splice(at..at, 1, cx),
            Change::Replaced(at) => scroller.remeasure_items(at..at + 1, cx),
            Change::Removed(at) => scroller.splice(at..at + 1, 0, cx),
        });
        cx.notify();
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

    fn render_messages(&self, cx: &mut Context<Self>) -> AnyElement {
        if self.timeline.is_empty() {
            return self.render_empty(cx);
        }
        let view = cx.entity();
        let images = self.images.clone();
        let on_profile = emit_from(cx.weak_entity());
        MessageScroller::new("messages", self.scroller.clone(), move |index, _, cx| {
            let this = view.read(cx);
            let Some(entry) = this.timeline.get(index) else {
                return div().into_any_element();
            };
            let continues_group = this.timeline.continues_group(index);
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
                .child(row)
                .into_any_element()
        })
        .with_row_style(StyleRefinement::default().px_0().pb_0())
        .with_list_style(StyleRefinement::default().pt_0().pb_4())
        .into_any_element()
    }

    fn render_empty(&self, cx: &mut Context<Self>) -> AnyElement {
        let muted = cx.theme().muted_foreground;
        let content = match &self.history {
            History::Loading { .. } | History::Idle => Spinner::new().into_any_element(),
            History::Failed(error) => self.render_history_error(error.clone(), cx),
            History::Complete => div()
                .text_color(muted)
                .child(format!("This is the start of #{}. Say hi!", self.name))
                .into_any_element(),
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
                    .on_click(cx.listener(|this, _, window, cx| this.retry_history(window, cx))),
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
                        .rounded_full()
                        .bg(cx.theme().popover)
                        .border_1()
                        .border_color(cx.theme().border)
                        .shadow_sm()
                        .child(content),
                )
                .into_any_element(),
        )
    }
}

impl Render for ChannelView {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        v_flex()
            .size_full()
            .min_w_0()
            .child(
                div()
                    .relative()
                    .flex_1()
                    .min_h_0()
                    .child(self.render_messages(cx))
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
