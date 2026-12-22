use gpui_kit::SharedString;

use super::ChannelSelected;
use super::channel_row::{self, ROW_GAP};
use super::voice_member_row;
use super::voice_row::VoiceRow;
use fluxer_model::{Channel, ChannelId};

pub(super) enum FlatRow {
    Category {
        id: ChannelId,
        name: SharedString,
        collapsed: bool,
    },
    Channel {
        channel: ChannelSelected,
        element_id: SharedString,
        selected: bool,
    },
    Voice(VoiceRow),
}

impl FlatRow {
    pub(super) fn channel(channel: &Channel, selected: bool) -> Self {
        Self::Channel {
            channel: channel.into(),
            element_id: channel.id.to_string().into(),
            selected,
        }
    }

    pub(super) fn category(channel: &Channel, collapsed: bool) -> Self {
        Self::Category {
            id: channel.id,
            name: channel.name.clone().unwrap_or_default().into(),
            collapsed,
        }
    }

    pub(super) fn is_category(&self, category: &ChannelId) -> bool {
        matches!(self, Self::Category { id, .. } if id == category)
    }

    pub(super) fn height(&self) -> f32 {
        ROW_GAP
            + match self {
                Self::Category { .. } | Self::Channel { .. } => channel_row::ROW_HEIGHT,
                Self::Voice(_) => voice_member_row::ROW_HEIGHT,
            }
    }

    pub(super) fn same(&self, other: &Self) -> bool {
        match (self, other) {
            (
                Self::Category {
                    id,
                    name,
                    collapsed,
                },
                Self::Category {
                    id: other_id,
                    name: other_name,
                    collapsed: other_collapsed,
                },
            ) => (id, name, collapsed) == (other_id, other_name, other_collapsed),
            (
                Self::Channel {
                    channel, selected, ..
                },
                Self::Channel {
                    channel: other_channel,
                    selected: other_selected,
                    ..
                },
            ) => (channel, selected) == (other_channel, other_selected),
            (Self::Voice(row), Self::Voice(other)) => row.same(other),
            _ => false,
        }
    }
}
