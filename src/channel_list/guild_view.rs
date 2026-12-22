use std::collections::HashSet;
use std::ops::Range;
use std::sync::Arc;

use gpui_kit::{ListAlignment, ListState, SharedString, Task, px};

use super::flat_row::FlatRow;
use super::fold::Fold;
use crate::shell::guild_rail::GuildSelected;
use crate::widgets::loadable::Loadable;
use fluxer_model::{ChannelChange, ChannelId, ChannelTree, GuildId};

pub(super) struct GuildView {
    pub id: GuildId,
    pub name: SharedString,
    pub banner: Option<SharedString>,
    pub channels: Loadable<Arc<ChannelTree>>,
    pub selected: Option<ChannelId>,
    pub restore: Option<ChannelId>,
    pub changed_meanwhile: Option<Vec<ChannelChange>>,
    pub collapsed: HashSet<ChannelId>,
    pub rows: Vec<FlatRow>,
    pub list_state: ListState,
    pub banner_folded: bool,
    pub fold: Option<Fold>,
    pub _load: Option<Task<()>>,
}

impl GuildView {
    pub(super) fn new(
        guild: &GuildSelected,
        channels: Loadable<Arc<ChannelTree>>,
        restore: Option<ChannelId>,
    ) -> Self {
        Self {
            id: guild.id,
            name: guild.name.clone(),
            banner: guild.banner.clone(),
            channels,
            selected: None,
            restore,
            changed_meanwhile: None,
            collapsed: HashSet::new(),
            rows: Vec::new(),
            list_state: ListState::new(0, ListAlignment::Top, px(200.)),
            banner_folded: false,
            fold: None,
            _load: None,
        }
    }

    pub(super) fn category_rows(&self, category: &ChannelId) -> Range<usize> {
        let Some(header) = self.rows.iter().position(|row| row.is_category(category)) else {
            return 0..0;
        };
        let start = header + 1;
        let end = self.rows[start..]
            .iter()
            .position(|row| matches!(row, FlatRow::Category { .. }))
            .map_or(self.rows.len(), |offset| start + offset);
        start..end
    }

    pub(super) fn mark_selected(&mut self) {
        for row in &mut self.rows {
            if let FlatRow::Channel {
                channel, selected, ..
            } = row
            {
                *selected = self.selected == Some(channel.id);
            }
        }
    }

    pub(super) fn show(&mut self, rows: Vec<FlatRow>) -> bool {
        let old = std::mem::replace(&mut self.rows, rows);
        let new = &self.rows;
        let listed = self.list_state.item_count();
        if listed != old.len() {
            self.list_state.splice(0..listed, new.len());
            return true;
        }
        let same = |(old, new): &(&FlatRow, &FlatRow)| old.same(new);
        let prefix = old.iter().zip(new).take_while(same).count();
        if prefix == old.len() && prefix == new.len() {
            return false;
        }
        let suffix = old[prefix..]
            .iter()
            .rev()
            .zip(new[prefix..].iter().rev())
            .take_while(same)
            .count();
        self.list_state
            .splice(prefix..old.len() - suffix, new.len() - prefix - suffix);
        true
    }
}
