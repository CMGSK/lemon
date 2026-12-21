use std::time::Duration;

use gpui_kit::assets::IconName;
use gpui_kit::*;

use crate::chat::{ChannelView, DeleteRequested};
use fluxer_model::MessageId;
use lemon_components::button::Button;
use lemon_components::dialog::Dialog;
use lemon_components::feedback::{Note, Notice};
use lemon_components::overlay::{Entrance, OverlayCloseRequested};
use lemon_theme::tokens::{Radius, Tokens};

const PREVIEW_HEIGHT: Pixels = px(320.);

pub(crate) struct DeleteConfirm {
    channel: WeakEntity<ChannelView>,
    message: MessageId,
    focus: FocusHandle,
    entrance: Entrance,
    error: Option<SharedString>,
    deleting: Option<Task<()>>,
}

impl EventEmitter<OverlayCloseRequested> for DeleteConfirm {}

impl DeleteConfirm {
    pub(crate) fn new(
        channel: WeakEntity<ChannelView>,
        request: &DeleteRequested,
        focus: FocusHandle,
    ) -> Self {
        Self {
            channel,
            message: request.message,
            focus,
            entrance: Entrance::new(Duration::from_millis(160)),
            error: request.error.clone(),
            deleting: None,
        }
    }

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
        if preview.is_none() && self.deleting.is_none() {
            cx.defer_in(window, |_, _, cx| cx.emit(OverlayCloseRequested));
        }
        let t = Tokens::get(cx);
        let (this, confirm) = (cx.weak_entity(), cx.weak_entity());
        let dialog = Dialog::new(
            "delete-message",
            "Delete Message",
            &self.focus,
            p,
            move |_, cx| {
                this.update(cx, |_, cx| cx.emit(OverlayCloseRequested)).ok();
            },
        )
        .description("Delete this message? Can't be undone.")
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
        .children(
            self.error
                .clone()
                .map(|error| Notice::error(format!("Couldn't delete it. {error}"))),
        )
        .child(Note::new("Tip: hold Shift when you delete to skip this."))
        .action(
            Button::new("delete-cancel", "Cancel")
                .on_click(cx.listener(|_, _, _, cx| cx.emit(OverlayCloseRequested))),
        )
        .action(
            Button::new("delete-confirm", "Delete")
                .icon(IconName::Trash)
                .danger()
                .busy(self.deleting.is_some())
                .on_click(cx.listener(|this, _, _, cx| this.delete(cx))),
        )
        .on_confirm(move |_, cx| {
            confirm.update(cx, |this, cx| this.delete(cx)).ok();
        });
        deferred(dialog).with_priority(1)
    }
}
