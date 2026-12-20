//! Fluxer's "Delete Message" confirmation: the message as it reads, and a
//! danger button that deletes it. Shift skips it from the message menu.

use std::time::Duration;

use gpui_kit::assets::IconName;
use gpui_kit::component::{h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use crate::api::MessageId;
use crate::components::chat::{ChannelView, DeleteRequested};
use crate::components::modal_overlay::{self, Entrance, OverlayCloseRequested};
use crate::design::button;
use crate::design::surface::raised;
use crate::design::tokens::{Radius, Tokens};

const WIDTH: Pixels = px(440.);
/// A long message shows its start and is cut off below.
const PREVIEW_HEIGHT: Pixels = px(320.);

pub(super) struct DeleteConfirm {
    channel: WeakEntity<ChannelView>,
    message: MessageId,
    focus: FocusHandle,
    entrance: Entrance,
    error: Option<SharedString>,
    deleting: Option<Task<()>>,
}

impl EventEmitter<OverlayCloseRequested> for DeleteConfirm {}

impl DeleteConfirm {
    pub(super) fn new(
        channel: WeakEntity<ChannelView>,
        request: &DeleteRequested,
        focus: FocusHandle,
    ) -> Self {
        Self {
            channel,
            message: request.message.clone(),
            focus,
            entrance: Entrance::new(Duration::from_millis(160)),
            error: request.error.clone(),
            deleting: None,
        }
    }

    /// Stays open until the server has deleted it, to say if it couldn't.
    fn delete(&mut self, cx: &mut Context<Self>) {
        if self.deleting.is_some() {
            return;
        }
        let Some(channel) = self.channel.upgrade() else {
            return cx.emit(OverlayCloseRequested);
        };
        let deleting = channel.update(cx, |channel, cx| channel.delete(&self.message, cx));
        self.error = None;
        self.deleting = Some(cx.spawn(async move |this, cx| {
            let result = deleting.await;
            this.update(cx, |this, cx| match result {
                Ok(()) => cx.emit(OverlayCloseRequested),
                Err(error) => {
                    this.deleting = None;
                    this.error = Some(error.to_string().into());
                    cx.notify();
                }
            })
            .ok();
        }));
        cx.notify();
    }
}

impl Render for DeleteConfirm {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = self.entrance.progress(window, cx);
        let preview = self
            .channel
            .upgrade()
            .and_then(|channel| channel.read(cx).preview(&self.message));
        // Someone else deleted it meanwhile, so there is nothing to confirm.
        if preview.is_none() && self.deleting.is_none() {
            cx.defer_in(window, |_, _, cx| cx.emit(OverlayCloseRequested));
        }
        let t = Tokens::get(cx);
        let deleting = self.deleting.is_some();
        let delete =
            button::tinted_with_icon("delete-confirm", IconName::Trash, "Delete", t.danger, cx)
                .when(deleting, |button| button.opacity(0.6))
                .when(!deleting, |button| {
                    button.on_click(cx.listener(|this, _, _, cx| this.delete(cx)))
                });
        let card = raised(cx)
            .id("delete-message")
            .w(WIDTH)
            .p(px(20.))
            .mt(px((1. - p) * 10.))
            .opacity(p)
            .occlude()
            .child(
                v_flex()
                    .gap(px(12.))
                    .text_color(t.ink)
                    .child(
                        div()
                            .text_size(px(18.))
                            .font_weight(FontWeight::SEMIBOLD)
                            .child("Delete Message"),
                    )
                    .child(
                        div()
                            .text_size(px(14.))
                            .text_color(t.ink_muted)
                            .child("Delete this message? Can't be undone."),
                    )
                    .children(preview.map(|preview| {
                        div()
                            .w_full()
                            .max_h(PREVIEW_HEIGHT)
                            .overflow_hidden()
                            .pb(px(8.))
                            .rounded(t.radius(Radius::Control))
                            .bg(t.well)
                            .shadow(vec![t.edge()])
                            .child(preview)
                    }))
                    .when_some(self.error.clone(), |this, error| {
                        this.child(
                            div()
                                .text_xs()
                                .text_color(t.danger)
                                .child(format!("Couldn't delete it. {error}")),
                        )
                    })
                    .child(
                        div()
                            .text_xs()
                            .text_color(t.ink_faint)
                            .child("Tip: hold Shift when you choose Delete message to skip this."),
                    )
                    .child(
                        h_flex()
                            .justify_end()
                            .gap(px(8.))
                            .child(
                                button::raised("delete-cancel", "Cancel", cx)
                                    .on_click(modal_overlay::dismiss_listener(cx)),
                            )
                            .child(delete),
                    ),
            );
        let frame = div()
            .id("delete-overlay")
            .track_focus(&self.focus)
            .on_key_down(cx.listener(|this, event: &KeyDownEvent, _, cx| {
                if event.keystroke.key == "enter" {
                    cx.stop_propagation();
                    this.delete(cx);
                }
            }));
        let backdrop = modal_overlay::backdrop("delete-backdrop", cx);
        modal_overlay::render(frame, backdrop, card, cx)
    }
}
