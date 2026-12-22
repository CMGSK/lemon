use gpui_kit::*;

use super::{KeptGuild, MainView};
use crate::members::guild_roles::GuildRoles;
use crate::prefetch::Pointing;
use fluxer_model::{ChannelId, GuildId, UserId};

#[derive(Clone, PartialEq)]
pub(super) enum Aim {
    Channel(ChannelId),
    Guild(GuildId),
    Profile(UserId),
}

impl MainView {
    pub(super) fn point(&mut self, aim: Aim, entered: bool, cx: &mut Context<Self>) {
        let pointing = Pointing { at: aim, entered };
        self.aim
            .follow(&pointing, cx, |this, aim, cx| this.fetch_ahead(aim, cx));
    }

    fn fetch_ahead(&mut self, aim: Aim, cx: &mut Context<Self>) {
        match aim {
            Aim::Channel(channel) => {
                drop(self.lookahead.newest(&channel));
            }
            Aim::Guild(guild) => {
                drop(self.lookahead.tree(&guild));
                if self.guild.as_ref().is_some_and(|open| open.id == guild) {
                    return;
                }
                let roles = match self.guilds.get(&guild) {
                    Some(kept) => kept.roles.clone(),
                    None => {
                        let seeded = self.ready_roles.remove(&guild);
                        let roles = cx.new(|cx| {
                            let mut roles = GuildRoles::new(self.session.clone(), guild);
                            if let Some(seeded) = seeded {
                                roles.seed(seeded, cx);
                            }
                            roles
                        });
                        let kept = KeptGuild {
                            roles: roles.clone(),
                            members: None,
                        };
                        self.guilds.keep(guild, kept);
                        roles
                    }
                };
                roles.update(cx, |roles, cx| roles.load(cx));
            }
            Aim::Profile(user) => {
                let guild = self.guild.as_ref().map(|guild| &guild.id);
                drop(self.lookahead.profile(guild, &user));
            }
        }
    }
}
