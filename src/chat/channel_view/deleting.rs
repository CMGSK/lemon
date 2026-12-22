use gpui_kit::*;

use super::{ChannelView, DeleteRequested};
use crate::chat::timeline::Entry;
use crate::runtime::{RUNTIME, settled};
use fluxer_client::{self as api, MessageEvent};
use fluxer_model::{MessageId, Permissions};

impl ChannelView {
    pub(super) fn can_delete(&self, entry: &Entry, cx: &App) -> bool {
        entry.author.id == self.me.id
            || self
                .permissions
                .as_ref()
                .is_some_and(|permissions| permissions.can(Permissions::MANAGE_MESSAGES, cx))
    }

    pub(super) fn request_delete(
        &mut self,
        id: &MessageId,
        skip_confirm: bool,
        cx: &mut Context<Self>,
    ) {
        let message = *id;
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
                    });
                })
                .ok();
            }
        })
        .detach();
    }

    pub fn delete(&self, id: &MessageId, cx: &mut Context<Self>) -> Task<api::Result<()>> {
        let (session, channel, id) = (self.session.clone(), self.channel, *id);
        let request = RUNTIME.spawn(async move { session.delete_message(&channel, &id).await });
        cx.spawn(async move |this, cx| {
            let result = settled(request).await;
            if result.is_ok() {
                this.update(cx, |this, cx| {
                    this.apply_live(
                        MessageEvent::Deleted {
                            id,
                            channel_id: channel,
                        },
                        cx,
                    );
                })
                .ok();
            }
            result
        })
    }
}
