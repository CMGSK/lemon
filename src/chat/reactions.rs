use std::sync::Arc;
use std::time::{Duration, Instant};

use fluxer_model::{Reaction, ReactionChange, ReactionEmoji, UserId};

pub const LEAVE: Duration = Duration::from_millis(320);

#[derive(Clone, Default, PartialEq, Eq, Debug)]
pub struct Reactions {
    chips: Arc<Vec<Chip>>,
    leaving: Arc<Vec<Leaving>>,
}

#[derive(Clone, PartialEq, Eq, Debug)]
pub struct Chip {
    pub emoji: ReactionEmoji,
    pub count: u32,
    pub me: bool,
    pub bump: Option<Bump>,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Bump {
    pub at: Instant,
    pub rose: bool,
    pub fresh: bool,
    pub mine: bool,
}

#[derive(Clone, PartialEq, Eq, Debug)]
pub struct Leaving {
    pub chip: Chip,
    pub slot: usize,
    pub at: Instant,
}

impl Reactions {
    pub fn new(reactions: Vec<Reaction>) -> Self {
        Self {
            chips: Arc::new(
                reactions
                    .into_iter()
                    .filter(|reaction| reaction.count > 0)
                    .map(|reaction| Chip {
                        emoji: reaction.emoji,
                        count: reaction.count,
                        me: reaction.me,
                        bump: None,
                    })
                    .collect(),
            ),
            leaving: Arc::default(),
        }
    }

    pub fn is_empty(&self) -> bool {
        self.chips.is_empty()
    }

    pub fn shows_anything(&self) -> bool {
        !self.is_empty() || self.leaving().next().is_some()
    }

    pub fn chips(&self) -> &[Chip] {
        &self.chips
    }

    pub fn leaving(&self) -> impl Iterator<Item = &Leaving> {
        self.leaving.iter().filter(|it| it.at.elapsed() < LEAVE)
    }

    pub fn matches(&self, reactions: &[Reaction]) -> bool {
        let live = reactions.iter().filter(|reaction| reaction.count > 0);
        self.chips.len() == live.clone().count()
            && self.chips.iter().zip(live).all(|(chip, reaction)| {
                chip.emoji == reaction.emoji
                    && chip.emoji.animated == reaction.emoji.animated
                    && chip.count == reaction.count
                    && chip.me == reaction.me
            })
    }

    pub fn mine(&self, emoji: &ReactionEmoji) -> bool {
        self.position(emoji).is_some_and(|at| self.chips[at].me)
    }

    pub fn add(&mut self, emoji: ReactionEmoji) -> bool {
        self.grow(emoji, false);
        true
    }

    pub fn remove(&mut self, emoji: &ReactionEmoji) -> bool {
        self.shrink(emoji, false)
    }

    pub fn set_mine(&mut self, emoji: &ReactionEmoji, mine: bool) -> bool {
        if self.mine(emoji) == mine {
            return false;
        }
        if mine {
            self.grow(emoji.clone(), true);
            true
        } else {
            self.shrink(emoji, true)
        }
    }

    pub fn apply(&mut self, change: ReactionChange, me: &UserId) -> bool {
        match change {
            ReactionChange::Added { user, emoji } if &user == me => self.set_mine(&emoji, true),
            ReactionChange::Removed { user, emoji } if &user == me => self.set_mine(&emoji, false),
            ReactionChange::Added { emoji, .. } => self.add(emoji),
            ReactionChange::Removed { emoji, .. } => self.remove(&emoji),
            ReactionChange::ClearedEmoji(emoji) => self.clear_emoji(&emoji),
            ReactionChange::Cleared => self.clear(),
        }
    }

    pub fn clear_emoji(&mut self, emoji: &ReactionEmoji) -> bool {
        let Some(at) = self.position(emoji) else {
            return false;
        };
        self.leave(at);
        true
    }

    pub fn clear(&mut self) -> bool {
        let had = !self.chips.is_empty();
        while !self.chips.is_empty() {
            self.leave(self.chips.len() - 1);
        }
        had
    }

    fn grow(&mut self, emoji: ReactionEmoji, mine: bool) {
        let at = Instant::now();
        if self.leaving.iter().any(|it| it.chip.emoji == emoji) {
            Arc::make_mut(&mut self.leaving).retain(|it| it.chip.emoji != emoji);
        }
        let chips = Arc::make_mut(&mut self.chips);
        match chips.iter_mut().find(|chip| chip.emoji == emoji) {
            Some(chip) => {
                chip.emoji.animated |= emoji.animated;
                chip.count += 1;
                chip.me |= mine;
                chip.bump = Some(Bump {
                    at,
                    rose: true,
                    fresh: false,
                    mine,
                });
            }
            None => chips.push(Chip {
                emoji,
                count: 1,
                me: mine,
                bump: Some(Bump {
                    at,
                    rose: true,
                    fresh: true,
                    mine,
                }),
            }),
        }
    }

    fn shrink(&mut self, emoji: &ReactionEmoji, mine: bool) -> bool {
        let Some(at) = self.position(emoji) else {
            return false;
        };
        if self.chips[at].count <= 1 {
            self.leave(at);
            return true;
        }
        let chip = &mut Arc::make_mut(&mut self.chips)[at];
        chip.count -= 1;
        if mine {
            chip.me = false;
        }
        chip.bump = Some(Bump {
            at: Instant::now(),
            rose: false,
            fresh: false,
            mine,
        });
        true
    }

    fn leave(&mut self, slot: usize) {
        let chip = Arc::make_mut(&mut self.chips).remove(slot);
        let leaving = Arc::make_mut(&mut self.leaving);
        leaving.retain(|it| it.at.elapsed() < LEAVE);
        leaving.push(Leaving {
            chip,
            slot,
            at: Instant::now(),
        });
    }

    fn position(&self, emoji: &ReactionEmoji) -> Option<usize> {
        self.chips.iter().position(|chip| chip.emoji == *emoji)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn lemon() -> ReactionEmoji {
        ReactionEmoji::unicode("🍋")
    }

    fn tally(reactions: &Reactions) -> Vec<(String, u32, bool)> {
        reactions
            .chips()
            .iter()
            .map(|chip| (chip.emoji.name.clone(), chip.count, chip.me))
            .collect()
    }

    #[test]
    fn our_toggle_and_its_echo_count_once() {
        let mut reactions = Reactions::default();
        assert!(reactions.set_mine(&lemon(), true));
        assert!(!reactions.set_mine(&lemon(), true));
        assert_eq!(tally(&reactions), [("🍋".into(), 1, true)]);
        assert!(reactions.chips()[0].bump.is_some_and(|bump| bump.fresh));
    }

    #[test]
    fn others_join_and_leave_a_chip() {
        let mut reactions = Reactions::default();
        reactions.set_mine(&lemon(), true);
        reactions.add(lemon());
        assert_eq!(tally(&reactions), [("🍋".into(), 2, true)]);
        reactions.set_mine(&lemon(), false);
        assert_eq!(tally(&reactions), [("🍋".into(), 1, false)]);
        let bump = reactions.chips()[0].bump.expect("bumped");
        assert!(!bump.rose && !bump.fresh);
        reactions.remove(&lemon());
        assert!(reactions.is_empty());
    }

    #[test]
    fn live_events_tell_our_echo_from_others() {
        let me = UserId::new(1);
        let them = UserId::new(2);
        let mut reactions = Reactions::default();
        reactions.set_mine(&lemon(), true);
        let echo = ReactionChange::Added {
            user: me,
            emoji: lemon(),
        };
        assert!(!reactions.apply(echo, &me));
        let theirs = ReactionChange::Added {
            user: them,
            emoji: lemon(),
        };
        assert!(reactions.apply(theirs, &me));
        assert_eq!(tally(&reactions), [("🍋".into(), 2, true)]);
    }

    #[test]
    fn clearing_drops_chips() {
        let mut reactions = Reactions::default();
        reactions.add(lemon());
        reactions.add(ReactionEmoji::unicode("👍"));
        assert!(reactions.clear_emoji(&lemon()));
        assert_eq!(tally(&reactions), [("👍".into(), 1, false)]);
        assert!(reactions.clear());
        assert!(!reactions.clear());
    }

    #[test]
    fn a_chip_that_drops_to_nothing_leaves_from_its_place() {
        let mut reactions = Reactions::default();
        reactions.add(lemon());
        reactions.add(ReactionEmoji::unicode("👍"));
        reactions.remove(&lemon());
        assert_eq!(tally(&reactions), [("👍".into(), 1, false)]);
        let leaving: Vec<_> = reactions.leaving().collect();
        assert_eq!(leaving.len(), 1);
        assert_eq!(
            (leaving[0].chip.emoji.clone(), leaving[0].slot),
            (lemon(), 0)
        );
        assert!(reactions.shows_anything());
        reactions.set_mine(&lemon(), true);
        assert_eq!(reactions.leaving().count(), 0);
        let bump = reactions.chips()[1].bump.expect("bumped");
        assert!(bump.fresh && bump.mine);
    }

    #[test]
    fn removing_an_unknown_emoji_changes_nothing() {
        let mut reactions = Reactions::default();
        assert!(!reactions.remove(&lemon()));
        assert!(!reactions.set_mine(&lemon(), false));
    }
}
