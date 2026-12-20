use std::collections::HashMap;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

use gpui_kit::{Context, EventEmitter, SharedString, Task};
use jiff::Timestamp;

use super::composer::Submit;
use crate::api::{ChannelId, Message, MessageEvent, Session, UserId};
use crate::runtime::RUNTIME;

/// one queue per channel with pending sends, owned by the current session
pub struct SendQueue {
    session: Session,
    author: UserId,
    channels: HashMap<ChannelId, ChannelQueue>,
}

#[derive(Default)]
struct ChannelQueue {
    pending: Vec<Pending>,
    in_flight: Option<Task<()>>,
}

impl ChannelQueue {
    fn next(&self) -> Option<&Pending> {
        if self.in_flight.is_some() {
            return None;
        }
        // Failed sends stay visible for retry without blocking later messages
        self.pending.iter().find(|send| send.error.is_none())
    }

    fn is_empty(&self) -> bool {
        self.in_flight.is_none() && self.pending.is_empty()
    }
}

#[derive(Clone)]
pub(super) struct Pending {
    pub nonce: Nonce,
    pub submission: Submit,
    pub submitted_at: Timestamp,
    pub error: Option<SharedString>,
}

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub(super) struct Nonce(Arc<str>);

pub struct SendFinished {
    pub channel: ChannelId,
    pub(super) nonce: Nonce,
    pub result: Result<Message, SharedString>,
}

impl EventEmitter<SendFinished> for SendQueue {}

impl Pending {
    pub fn new(submission: Submit) -> Self {
        static COUNTER: AtomicU64 = AtomicU64::new(0);
        let count = COUNTER.fetch_add(1, Ordering::Relaxed);
        let submitted_at = Timestamp::now();
        let micros = submitted_at.as_microsecond();
        Self {
            nonce: Nonce(format!("{micros}{count}").into()),
            submission,
            submitted_at,
            error: None,
        }
    }
}

impl Nonce {
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl SendQueue {
    pub fn new(session: Session, author: UserId) -> Self {
        Self {
            session,
            author,
            channels: HashMap::new(),
        }
    }

    pub(super) fn session(&self) -> &Session {
        &self.session
    }

    pub(super) fn pending(&self, channel: &ChannelId) -> &[Pending] {
        self.channels
            .get(channel)
            .map_or(&[], |queue| queue.pending.as_slice())
    }

    pub(super) fn enqueue(&mut self, channel: &ChannelId, send: Pending, cx: &mut Context<Self>) {
        self.channels
            .entry(channel.clone())
            .or_default()
            .pending
            .push(send);
        self.send_next(channel, cx);
    }

    pub(super) fn retry(
        &mut self,
        channel: &ChannelId,
        nonce: &Nonce,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(send) = self.channels.get_mut(channel).and_then(|queue| {
            queue
                .pending
                .iter_mut()
                .find(|send| &send.nonce == nonce && send.error.is_some())
        }) else {
            return false;
        };
        send.error = None;
        self.send_next(channel, cx);
        true
    }

    pub fn apply_live(&mut self, event: &MessageEvent) {
        if let MessageEvent::Created(message) = event {
            self.acknowledge(message);
        }
    }

    /// An echo can arrive before the POST finishes or after it reports an error.
    /// Keeping the slot occupied until the POST finishes separates delivery
    /// confirmation from request completion and prevents the next POST from starting early.
    pub(super) fn acknowledge(&mut self, message: &Message) -> Option<Nonce> {
        if message.author.id != self.author {
            return None;
        }
        let nonce = message.nonce.as_deref()?;
        let queue = self.channels.get_mut(&message.channel_id)?;
        let index = queue
            .pending
            .iter()
            .position(|send| send.nonce.as_str() == nonce)?;
        let nonce = queue.pending.remove(index).nonce;
        if queue.is_empty() {
            self.channels.remove(&message.channel_id);
        }
        Some(nonce)
    }

    fn send_next(&mut self, channel: &ChannelId, cx: &mut Context<Self>) {
        let queue = self
            .channels
            .get_mut(channel)
            .expect("channel queue exists");
        let Some(send) = queue.next().cloned() else {
            if queue.is_empty() {
                self.channels.remove(channel);
            }
            return;
        };

        let session = self.session.clone();
        let channel = channel.clone();
        queue.in_flight = Some(cx.spawn(async move |this, cx| {
            let request_channel = channel.clone();
            let request_nonce = send.nonce.clone();
            let Submit {
                text,
                uploads,
                reply,
                ..
            } = send.submission;
            let result = RUNTIME
                .spawn(async move {
                    session
                        .send_message(
                            &request_channel,
                            &text,
                            request_nonce.as_str(),
                            reply.as_ref(),
                            &uploads,
                        )
                        .await
                })
                .await
                .unwrap_or_else(|error| Err(error.into()))
                .inspect_err(|_| {
                    tracing::error!("Could not send message");
                })
                .map_err(|error| SharedString::from(error.to_string()));
            this.update(cx, |this, cx| {
                this.finish(channel, send.nonce, result, cx);
            })
            .ok();
        }));
    }

    fn finish(
        &mut self,
        channel: ChannelId,
        nonce: Nonce,
        result: Result<Message, SharedString>,
        cx: &mut Context<Self>,
    ) {
        let queue = self
            .channels
            .get_mut(&channel)
            .expect("channel queue exists");
        queue.in_flight = None;
        if let Some(index) = queue.pending.iter().position(|send| send.nonce == nonce) {
            match &result {
                Ok(_) => {
                    queue.pending.remove(index);
                }
                Err(error) => queue.pending[index].error = Some(error.clone()),
            }
            cx.emit(SendFinished {
                channel: channel.clone(),
                nonce,
                result,
            });
        }
        self.send_next(&channel, cx);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn send(text: &'static str) -> Pending {
        Pending::new(Submit {
            text: text.into(),
            uploads: Vec::new(),
            mentioned: Vec::new(),
            reply: None,
        })
    }

    #[test]
    fn a_busy_channel_preserves_its_order_without_blocking_another_channel() {
        let mut first = ChannelQueue {
            pending: vec![send("upload"), send("follow-up"), send("last")],
            in_flight: None,
        };
        let second = ChannelQueue {
            pending: vec![send("other channel")],
            in_flight: None,
        };

        assert_eq!(first.next().unwrap().submission.text, "upload");
        first.in_flight = Some(Task::ready(()));
        assert!(first.next().is_none());
        assert_eq!(second.next().unwrap().submission.text, "other channel");

        first.in_flight = None;
        first.pending[0].error = Some("upload failed".into());
        assert_eq!(first.next().unwrap().submission.text, "follow-up");
        first.pending.remove(1);
        assert_eq!(first.next().unwrap().submission.text, "last");
    }
}
