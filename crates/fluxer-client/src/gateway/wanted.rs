use fluxer_model::{ChannelId, GuildId, MemberRange};

use super::{JoinId, VoiceFlags, VoiceJoin};

#[derive(Clone, Default)]
pub(super) struct Wanted {
    pub(super) focus: Option<GuildId>,
    pub(super) members: Option<(ChannelId, Vec<MemberRange>)>,
    pub(super) members_asked: u64,
    pub(super) voice: Option<VoiceJoin>,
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
    Update(JoinId, VoiceFlags),
    Leave(JoinId),
    SubscribeMembers(Option<(ChannelId, Vec<MemberRange>)>),
    RequestMembers(Search),
}

impl Wanted {
    pub(super) fn commands_to(&self, next: &Self) -> Vec<Command> {
        let mut commands = Vec::new();
        let refocus = next.focus != self.focus;
        if refocus && let Some(guild) = next.focus {
            commands.push(Command::Focus(guild));
        }
        if refocus || next.members != self.members || next.members_asked != self.members_asked {
            commands.push(Command::SubscribeMembers(next.members.clone()));
        }
        match (&self.voice, &next.voice) {
            (current, Some(join)) if current.as_ref().map(|join| join.id) != Some(join.id) => {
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
