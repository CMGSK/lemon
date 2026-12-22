use gpui_kit::component::v_flex;
use gpui_kit::*;

use super::animated_row::animated_row;
use super::history::History;
use super::row_key::RowKey;
use super::{ChannelView, ReactionPickRequested};
use crate::chat::channel_welcome::ChannelWelcome;
use crate::chat::day_divider::DayDivider;
use crate::chat::hover_scope::HoverScope;
use crate::chat::message_row::MessageRow;
use crate::chat::react_actions::ReactActions;
use crate::chat::timeline::{Delivery, Entry, Row, day_label};
use crate::members::profile_trigger::emit_from;

impl ChannelView {
    pub(super) fn author_color(&self, entry: &Entry, cx: &App) -> Option<u32> {
        let permissions = self.permissions.as_ref().filter(|_| !entry.by_webhook)?;
        let member_roles = permissions
            .directory
            .read(cx)
            .member_roles(&permissions.guild, &entry.author.id)?;
        permissions
            .roles
            .read(cx)
            .roles()
            .member_color(member_roles)
    }
}

pub(super) fn list_item(
    view: &Entity<ChannelView>,
    index: usize,
    last: bool,
    window: &mut Window,
    cx: &mut App,
) -> AnyElement {
    let this = view.read(cx);
    let Some(entry) = this.timeline.get(index) else {
        return div().into_any_element();
    };
    let key = RowKey::of(&entry.delivery);
    let welcome = (index == 0 && matches!(this.history, History::Complete))
        .then(|| ChannelWelcome::new(this.name.clone(), this.kind));
    let divider = this
        .timeline
        .starts_day(index)
        .then(|| DayDivider::new(day_label(entry.item.day)));
    let arrival = this.row_arrivals.of(&key, window, cx);
    let gap = this
        .row_gaps
        .beside(&key, window, cx)
        .map(|(gone, gap)| (still_row(this, &gone.row, gone.continues_group, cx), gap));
    let row = if entry.item.animates() {
        animated_row(view, key, index, cx).into_any_element()
    } else {
        hover_row(view, entry.item.group.clone(), index).into_any_element()
    };

    let head = v_flex().w_full().children(welcome).children(divider);
    let foot = if last { px(16.) } else { px(0.) };
    let row = match gap {
        Some((ghost, gap)) => gap.around(head, row, ghost),
        None => head.child(row),
    }
    .pb(foot);
    match arrival {
        Some(arrival) => arrival.around(row, foot).into_any_element(),
        None => row.into_any_element(),
    }
}

fn hover_row(view: &Entity<ChannelView>, group: SharedString, index: usize) -> HoverScope {
    let view = view.clone();
    HoverScope::new(
        ElementId::Name(group),
        move |hovered, on_hover, window, cx| {
            let this = view.read(cx);
            let Some(entry) = this.timeline.get(index) else {
                return Empty.into_any_element();
            };
            let pose = this
                .row_motions
                .pose(&RowKey::of(&entry.delivery), window, cx);
            build_message_row(this, &view, entry, index, cx)
                .pose(pose)
                .highlighted(hovered)
                .on_hover(on_hover)
                .into_any_element()
        },
    )
}

fn still_row(this: &ChannelView, row: &Row, continues_group: bool, cx: &App) -> MessageRow {
    MessageRow::new(row, continues_group)
        .custom_emoji(this.session.media().clone(), this.emotes.clone())
        .mentioned(row.item.mentions(&this.me.id))
        .author_color(this.author_color(&row.item, cx))
}

pub(super) fn build_message_row(
    this: &ChannelView,
    view: &Entity<ChannelView>,
    row: &Row,
    index: usize,
    cx: &App,
) -> MessageRow {
    let entry = &row.item;
    let continues_group = this.timeline.continues_group(index);
    let image_view = view.downgrade();
    let sent = row.delivery.id();
    let replying_to = this.composer.read(cx).replying_to();
    let jumped = this.jumped.as_ref().map(|(id, _)| id);
    let targeted = sent.is_some_and(|id| replying_to == Some(id) || jumped == Some(id));
    let mut message = still_row(this, row, continues_group, cx)
        .targeted(targeted)
        .on_image_preview(move |preview, cx| {
            image_view.update(cx, |_, cx| cx.emit(preview)).ok();
        });
    if !entry.by_webhook {
        message = message.on_profile(emit_from(view.downgrade()));
    }
    if let Some(id) = sent {
        let (toggle_view, pick_view) = (view.downgrade(), view.downgrade());
        let (toggle_id, pick_id) = (*id, *id);
        let actions = ReactActions::new(
            move |emoji, window, cx| {
                toggle_view
                    .update(cx, |this, cx| {
                        this.toggle_reaction(&toggle_id, emoji, window, cx);
                    })
                    .ok();
            },
            move |beside, _, cx| {
                let message = pick_id;
                pick_view
                    .update(cx, |_, cx| {
                        cx.emit(ReactionPickRequested {
                            message: Some(message),
                            beside,
                        });
                    })
                    .ok();
            },
        );
        if this.can_delete(entry, cx) {
            let (delete_view, delete_id) = (view.clone(), *id);
            message = message.on_delete(move |skip_confirm, _, cx| {
                delete_view.update(cx, |this, cx| {
                    this.request_delete(&delete_id, skip_confirm, cx);
                });
            });
        }
        let (view, id) = (view.clone(), *id);
        message = message.reacting(actions).on_reply(move |window, cx| {
            view.update(cx, |this, cx| this.start_reply(&id, window, cx));
        });
    }
    if let Some(reply) = &entry.reply {
        let (view, id) = (view.clone(), reply.id);
        message = message.on_jump(move |_, window, cx| {
            view.update(cx, |this, cx| this.jump_to(&id, window, cx));
        });
    }
    if let Delivery::Failed { nonce, .. } = &row.delivery {
        let (view, nonce) = (view.clone(), nonce.clone());
        message = message.on_retry(move |_, _, cx| {
            view.update(cx, |this, cx| this.retry_send(&nonce, cx));
        });
    }
    message
}
