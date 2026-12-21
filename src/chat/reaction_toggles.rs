//! This account's reactions on their way to the server. Each reaction has one
//! request out at a time, so quick clicks cannot overtake each other, and only
//! the last click is sent after the one already out.

use std::collections::HashMap;

use tokio::sync::watch;

use fluxer_client::{self as api, Session};
use fluxer_model::{ChannelId, MessageId, ReactionEmoji};

#[derive(Default)]
pub struct ReactionToggles(HashMap<Key, watch::Sender<bool>>);

type Key = (MessageId, String);

fn key(message: &MessageId, emoji: &ReactionEmoji) -> Key {
    (*message, emoji.id.as_ref().unwrap_or(&emoji.name).clone())
}

impl ReactionToggles {
    /// Whether the server has yet to answer for `emoji` on `message`. Until
    /// then the gateway may still report an earlier click.
    pub fn pending(&self, message: &MessageId, emoji: &ReactionEmoji) -> bool {
        self.0.contains_key(&key(message, emoji))
    }

    /// Asks for the reaction to be `on`. Returns what to follow with
    /// [`settle`], unless a request already out will see to it.
    pub fn want(
        &mut self,
        message: &MessageId,
        emoji: &ReactionEmoji,
        on: bool,
    ) -> Option<watch::Receiver<bool>> {
        let key = key(message, emoji);
        if let Some(wanted) = self.0.get(&key) {
            wanted.send_replace(on);
            return None;
        }
        let (wanted, latest) = watch::channel(on);
        self.0.insert(key, wanted);
        Some(latest)
    }

    /// The requests are over. Returns whether the reaction was last wanted on.
    pub fn finish(&mut self, message: &MessageId, emoji: &ReactionEmoji) -> Option<bool> {
        let wanted = self.0.remove(&key(message, emoji))?;
        Some(*wanted.borrow())
    }
}

/// Sends what is wanted until the server has it. The server starts out with `on`.
pub async fn settle(
    session: Session,
    channel: ChannelId,
    message: MessageId,
    emoji: ReactionEmoji,
    mut on: bool,
    latest: watch::Receiver<bool>,
) -> api::Result<Settled> {
    loop {
        let wanted = *latest.borrow();
        if wanted == on {
            return Ok(Settled { on, refused: false });
        }
        let answer = if wanted {
            session.add_reaction(&channel, &message, &emoji).await
        } else {
            session.remove_reaction(&channel, &message, &emoji).await
        };
        if answer.is_err() {
            return Ok(Settled { on, refused: true });
        }
        on = wanted;
    }
}

pub struct Settled {
    /// Whether the server has the reaction.
    pub on: bool,
    /// Whether it turned down the last request.
    pub refused: bool,
}
