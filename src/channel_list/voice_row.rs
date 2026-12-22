use std::time::Instant;

use gpui_kit::*;

use super::FlatRow;
use super::voice_member_row::LiveVoiceMemberRow;
use crate::call::members::VoiceMember;
use fluxer_model::ChannelId;
use lemon_theme::motion::{self, Ramp};

#[derive(Clone)]
pub(super) enum Face {
    Live(Entity<LiveVoiceMemberRow>),
    Plain(VoiceMember),
}

#[derive(Clone)]
pub(super) struct VoiceRow {
    pub channel: ChannelId,
    pub connection: SharedString,
    pub face: Face,
    pub gone: bool,
    ramp: Option<Ramp>,
}

impl VoiceRow {
    pub fn new(channel: ChannelId, connection: SharedString, face: Face) -> Self {
        Self {
            channel,
            connection,
            face,
            gone: false,
            ramp: None,
        }
    }

    pub fn same(&self, other: &Self) -> bool {
        self.is(other)
            && self.gone == other.gone
            && match (&self.face, &other.face) {
                (Face::Live(a), Face::Live(b)) => a.entity_id() == b.entity_id(),
                (Face::Plain(a), Face::Plain(b)) => {
                    a.muted == b.muted
                        && a.deafened == b.deafened
                        && a.streaming == b.streaming
                        && a.author.name == b.author.name
                        && a.author.avatar == b.author.avatar
                }
                _ => false,
            }
    }

    pub fn shown(&self, window: &Window, cx: &App) -> Option<f32> {
        let shown = self.ramp?.sample(window, cx);
        (shown < 1.).then_some(shown)
    }

    fn is(&self, other: &Self) -> bool {
        self.channel == other.channel && self.connection == other.connection
    }

    fn moving(&self, now: Instant) -> bool {
        self.ramp.is_some_and(|ramp| ramp.moving(now))
    }

    fn leave(&self, now: Instant) -> Option<Self> {
        if self.gone {
            return self.moving(now).then(|| self.clone());
        }
        let mut ramp = self.ramp.unwrap_or(Ramp::new(1., 1., motion::QUICK, now));
        ramp.turn(0., motion::leaving(motion::STANDARD), now);
        Some(Self {
            gone: true,
            ramp: Some(ramp),
            ..self.clone()
        })
    }

    fn join(&mut self, before: Option<&Self>, now: Instant) {
        self.ramp = match before {
            None => Some(Ramp::new(0., 1., motion::STANDARD, now)),
            Some(before) => before.ramp.map(|mut ramp| {
                if before.gone {
                    ramp.turn(1., motion::STANDARD, now);
                }
                ramp
            }),
        };
    }
}

fn voices(rows: &[FlatRow]) -> impl Iterator<Item = &VoiceRow> {
    rows.iter().filter_map(|row| match row {
        FlatRow::Voice(row) => Some(row),
        _ => None,
    })
}

fn channel_at(rows: &[FlatRow], channel: &ChannelId) -> Option<usize> {
    rows.iter()
        .position(|row| matches!(row, FlatRow::Channel { channel: at, .. } if at.id == *channel))
}

pub(super) fn weave(old: &[FlatRow], rows: &mut Vec<FlatRow>, now: Instant) {
    for row in rows.iter_mut() {
        if let FlatRow::Voice(row) = row {
            let before = voices(old).find(|before| before.is(row));
            if before.is_some() || channel_at(old, &row.channel).is_some() {
                row.join(before, now);
            }
        }
    }
    let mut above: Option<&VoiceRow> = None;
    for before in voices(old) {
        let beside = above
            .replace(before)
            .filter(|above| above.channel == before.channel);
        if voices(rows).any(|row| row.is(before)) {
            continue;
        }
        let Some(leaving) = before.leave(now) else {
            above = beside;
            continue;
        };
        let at = beside
            .and_then(|beside| {
                rows.iter()
                    .position(|row| matches!(row, FlatRow::Voice(row) if row.is(beside)))
            })
            .or_else(|| channel_at(rows, &before.channel));
        if let Some(at) = at {
            rows.insert(at + 1, FlatRow::Voice(leaving));
        }
    }
}

pub(super) enum Moving {
    Done,
    Running,
    Left,
}

pub(super) fn drive(rows: &mut [FlatRow], list: &ListState, now: Instant) -> Moving {
    let mut state = Moving::Done;
    for (at, row) in rows.iter_mut().enumerate() {
        let FlatRow::Voice(row) = row else {
            continue;
        };
        if row.ramp.is_none() {
            continue;
        }
        list.remeasure_items(at..at + 1);
        if row.moving(now) {
            if !matches!(state, Moving::Left) {
                state = Moving::Running;
            }
        } else if row.gone {
            state = Moving::Left;
        } else {
            row.ramp = None;
        }
    }
    state
}

#[cfg(test)]
mod tests {
    use std::time::{Duration, Instant};

    use super::{Face, FlatRow, VoiceRow, voices, weave};
    use crate::call::members::VoiceMember;
    use crate::channel_list::ChannelSelected;
    use crate::chat::Author;
    use fluxer_model::{ChannelId, ChannelKind, UserId};

    const LONG: Duration = Duration::from_secs(1);

    fn rows(channels: &[(u64, &[&'static str])]) -> Vec<FlatRow> {
        let mut rows = Vec::new();
        for (id, names) in channels {
            let id = ChannelId::new(*id);
            rows.push(FlatRow::Channel {
                channel: ChannelSelected {
                    id,
                    kind: ChannelKind::Voice,
                    name: "voice".into(),
                    bitrate: None,
                    overwrites: Vec::new().into(),
                },
                element_id: "channel".into(),
                selected: false,
            });
            for name in *names {
                let member = VoiceMember {
                    connection_id: (*name).into(),
                    author: Author {
                        id: UserId::new(1),
                        name: (*name).into(),
                        avatar: None,
                    },
                    muted: false,
                    deafened: false,
                    streaming: false,
                };
                let row = VoiceRow::new(id, (*name).into(), Face::Plain(member));
                rows.push(FlatRow::Voice(row));
            }
        }
        rows
    }

    fn after(old: &[FlatRow], mut new: Vec<FlatRow>, now: Instant) -> Vec<FlatRow> {
        weave(old, &mut new, now);
        new
    }

    fn shown(rows: &[FlatRow], now: Instant) -> Vec<(&str, f32)> {
        voices(rows)
            .map(|row| {
                let shown = row.ramp.map_or(1., |ramp| ramp.at(now));
                (row.connection.as_ref(), shown)
            })
            .collect()
    }

    #[test]
    fn people_who_leave_fade_where_they_were() {
        let now = Instant::now();
        let old = rows(&[(1, &["a", "b", "c", "d"]), (2, &[])]);
        let left = after(&old, rows(&[(1, &["a", "d"]), (2, &[])]), now);
        assert_eq!(
            voices(&left)
                .map(|row| (row.connection.as_ref(), row.gone))
                .collect::<Vec<_>>(),
            [("a", false), ("b", true), ("c", true), ("d", false)]
        );
        assert!(shown(&left, now).iter().all(|(_, shown)| *shown == 1.));
        assert_eq!(shown(&left, now + LONG)[1..3], [("b", 0.), ("c", 0.)]);

        let settled = after(&left, rows(&[(1, &["a", "d"]), (2, &[])]), now + LONG);
        assert_eq!(voices(&settled).count(), 2);
    }

    #[test]
    fn someone_moving_between_channels_leaves_one_and_joins_the_other() {
        let now = Instant::now();
        let old = rows(&[(1, &["a"]), (2, &["b"])]);
        let moved = after(&old, rows(&[(1, &[]), (2, &["a", "b"])]), now);
        assert_eq!(shown(&moved, now), [("a", 1.), ("a", 0.), ("b", 1.)]);
        assert_eq!(shown(&moved, now + LONG), [("a", 0.), ("a", 1.), ("b", 1.)]);
    }

    #[test]
    fn someone_who_comes_right_back_turns_around() {
        let now = Instant::now();
        let old = rows(&[(1, &["a"])]);
        let left = after(&old, rows(&[(1, &[])]), now);
        let half = now + Duration::from_millis(30);
        let back = after(&left, rows(&[(1, &["a"])]), half);
        assert_eq!(shown(&back, half), shown(&left, half));
        assert_eq!(shown(&back, half + LONG), [("a", 1.)]);
    }

    #[test]
    fn a_channel_that_just_appeared_shows_its_people_at_once() {
        let now = Instant::now();
        let opened = after(&rows(&[]), rows(&[(1, &["a"])]), now);
        assert_eq!(shown(&opened, now), [("a", 1.)]);
        assert!(voices(&after(&opened, rows(&[]), now)).next().is_none());
    }
}
