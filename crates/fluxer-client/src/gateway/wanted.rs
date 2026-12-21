//! What the app wants from the server. Handles overwrite it, and the
//! connection sends only the difference from what it last applied, so changes
//! made while it reconnects or works collapse into the latest.

use fluxer_model::{ChannelId, GuildId, MemberRange};

use super::{JoinId, VoiceFlags, VoiceJoin};

#[derive(Clone, Default)]
pub(super) struct Wanted {
    pub(super) focus: Option<GuildId>,
    pub(super) members: Option<(ChannelId, Vec<MemberRange>)>,
    pub(super) voice: Option<VoiceJoin>,
    /// The latest member search, sent once.
    pub(super) search: Option<Search>,
}

#[derive(Clone, PartialEq, Eq)]
pub(super) struct Search {
    pub(super) guild: GuildId,
    pub(super) query: String,
    pub(super) nonce: String,
}

pub(super) enum Command {
    Focus(GuildId),
    Join(VoiceJoin),
    /// Applies only while the join it names is the current one.
    Update(JoinId, VoiceFlags),
    Leave(JoinId),
    SubscribeMembers(Option<(ChannelId, Vec<MemberRange>)>),
    RequestMembers(Search),
}

impl Wanted {
    /// The commands that take a connection that applied `self` to `next`.
    pub(super) fn commands_to(&self, next: &Self) -> Vec<Command> {
        let mut commands = Vec::new();
        let refocus = next.focus != self.focus;
        if refocus && let Some(guild) = next.focus {
            commands.push(Command::Focus(guild));
        }
        // Focusing drops the member list, so it goes out again.
        if refocus || next.members != self.members {
            commands.push(Command::SubscribeMembers(next.members.clone()));
        }
        match (&self.voice, &next.voice) {
            (current, Some(join)) if current.as_ref().map(|join| join.id) != Some(join.id) => {
                // A join goes out with default flags, and the rest follow once
                // the server assigns the connection.
                commands.push(Command::Join(VoiceJoin {
                    flags: VoiceFlags::default(),
                    ..join.clone()
                }));
                if join.flags != VoiceFlags::default() {
                    commands.push(Command::Update(join.id, join.flags.clone()));
                }
            }
            (Some(current), Some(join)) if current.flags != join.flags => {
                commands.push(Command::Update(join.id, join.flags.clone()));
            }
            (Some(current), None) => commands.push(Command::Leave(current.id)),
            _ => {}
        }
        if next.search != self.search
            && let Some(search) = &next.search
        {
            commands.push(Command::RequestMembers(search.clone()));
        }
        commands
    }
}
