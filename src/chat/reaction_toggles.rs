use std::collections::HashMap;

use tokio::sync::watch;

use fluxer_client::{self as api, Session};
use fluxer_model::{ChannelId, Message, MessageId, Reaction, ReactionEmoji};

#[derive(Default)]
pub struct ReactionToggles {
    pending: HashMap<Key, Toggle>,
    catching_up: Option<Vec<(MessageId, ReactionEmoji)>>,
}

struct Toggle {
    emoji: ReactionEmoji,
    wanted: watch::Sender<bool>,
}

type Key = (MessageId, String);

fn key(message: &MessageId, emoji: &ReactionEmoji) -> Key {
    (*message, emoji.id.as_ref().unwrap_or(&emoji.name).clone())
}

impl ReactionToggles {
    pub fn pending(&self, message: &MessageId, emoji: &ReactionEmoji) -> bool {
        self.pending.contains_key(&key(message, emoji))
    }

    pub fn want(
        &mut self,
        message: &MessageId,
        emoji: &ReactionEmoji,
        on: bool,
    ) -> Option<watch::Receiver<bool>> {
        if let Some(reactions) = &mut self.catching_up
            && !reactions
                .iter()
                .any(|(id, saved)| id == message && saved == emoji)
        {
            reactions.push((*message, emoji.clone()));
        }
        let key = key(message, emoji);
        if let Some(toggle) = self.pending.get(&key) {
            toggle.wanted.send_replace(on);
            return None;
        }
        let (wanted, latest) = watch::channel(on);
        self.pending.insert(
            key,
            Toggle {
                emoji: emoji.clone(),
                wanted,
            },
        );
        Some(latest)
    }

    pub fn finish(&mut self, message: &MessageId, emoji: &ReactionEmoji) -> Option<bool> {
        let toggle = self.pending.remove(&key(message, emoji))?;
        Some(*toggle.wanted.borrow())
    }

    pub fn start_catch_up(&mut self) {
        self.catching_up.get_or_insert_with(|| {
            self.pending
                .iter()
                .map(|((id, _), toggle)| (*id, toggle.emoji.clone()))
                .collect()
        });
    }

    pub fn finish_catch_up(
        &mut self,
        page: &mut [Message],
        mine: impl Fn(&MessageId, &ReactionEmoji) -> Option<bool>,
    ) {
        for (id, emoji) in self.catching_up.take().into_iter().flatten() {
            if let Some(message) = page.iter_mut().find(|message| message.id == id)
                && let Some(mine) = mine(&id, &emoji)
            {
                set_snapshot_mine(&mut message.reactions, emoji, mine);
            }
        }
    }
}

fn set_snapshot_mine(reactions: &mut Vec<Reaction>, emoji: ReactionEmoji, mine: bool) {
    if let Some(reaction) = reactions
        .iter_mut()
        .find(|reaction| reaction.emoji == emoji)
    {
        if reaction.me != mine {
            reaction.me = mine;
            reaction.count = if mine {
                reaction.count.saturating_add(1)
            } else {
                reaction.count.saturating_sub(1)
            };
        }
    } else if mine {
        reactions.push(Reaction {
            emoji,
            count: 1,
            me: true,
        });
    }
}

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
    pub on: bool,
    pub refused: bool,
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    #[test]
    fn catch_up_keeps_a_removal_that_finished_while_waiting() {
        let id = MessageId::new(11);
        let lemon = ReactionEmoji::unicode("🍋");
        let mut toggles = ReactionToggles::default();
        let _request = toggles.want(&id, &lemon, false).expect("first toggle");
        toggles.start_catch_up();
        assert_eq!(toggles.finish(&id, &lemon), Some(false));

        let mut page = [serde_json::from_value(json!({
            "id": "11", "channel_id": "10", "type": 0, "content": "hello",
            "timestamp": "2026-01-01T10:00:00Z", "author": {"id": "2", "username": "kit"},
            "reactions": [{"emoji": {"name": "🍋"}, "count": 3, "me": true}]
        }))
        .expect("history message")];
        toggles.finish_catch_up(&mut page, |message, emoji| {
            assert_eq!(message, &id);
            assert_eq!(emoji, &lemon);
            Some(false)
        });
        assert_eq!(page[0].reactions[0].count, 2);
        assert!(!page[0].reactions[0].me);
    }
}
