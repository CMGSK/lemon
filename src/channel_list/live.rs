//! The open guild's channels as they load, and as the gateway changes them.

use std::sync::Arc;

use gpui_kit::Context;

use super::ChannelList;
use crate::prefetch::{self, Pending};
use crate::shell::guild_rail::GuildSelected;
use crate::widgets::loadable::Loadable;
use fluxer_model::{ChannelChange, ChannelTree, GuildId};

impl ChannelList {
    /// Shows `tree` once it lands. Channels already shown stay until then, and
    /// stay over an error.
    pub(crate) fn load_channels(
        &mut self,
        tree: Pending<Arc<ChannelTree>>,
        cx: &mut Context<Self>,
    ) {
        let Some(guild) = &mut self.guild else {
            return;
        };
        guild.changed_meanwhile = Some(Vec::new());
        let load = prefetch::deliver(self, tree, cx, |this, result, cx| {
            let Some(guild) = &mut this.guild else {
                return;
            };
            let changes = guild.changed_meanwhile.take().unwrap_or_default();
            match result {
                Ok(mut tree) => {
                    // The answer may have left before these changes came in,
                    // and applying one it already has does nothing.
                    for change in &changes {
                        Arc::make_mut(&mut tree).apply(change);
                    }
                    guild.channels = Loadable::Loaded(tree);
                }
                Err(_) if matches!(guild.channels, Loadable::Loaded(_)) => return,
                Err(error) => guild.channels = Loadable::Failed(error),
            }
            this.rebuild_rows(cx);
            this.try_restore(cx);
            cx.notify();
        });
        if let Some(guild) = &mut self.guild {
            guild._load = load;
        }
    }

    pub(crate) fn guild_changed(&mut self, changed: &GuildSelected, cx: &mut Context<Self>) {
        let Some(guild) = self.guild.as_mut().filter(|guild| guild.id == changed.id) else {
            return;
        };
        guild.name = changed.name.clone();
        guild.banner = changed.banner.clone();
        cx.notify();
    }

    pub(crate) fn channels_changed(
        &mut self,
        id: &GuildId,
        change: &ChannelChange,
        cx: &mut Context<Self>,
    ) {
        let Some(guild) = self.guild.as_mut().filter(|guild| guild.id == *id) else {
            return;
        };
        if let Some(changes) = &mut guild.changed_meanwhile {
            changes.push(change.clone());
        }
        let Loadable::Loaded(tree) = &mut guild.channels else {
            return;
        };
        Arc::make_mut(tree).apply(change);
        if self.rebuild_rows(cx) {
            cx.notify();
        }
    }
}
