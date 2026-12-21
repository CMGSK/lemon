use gpui_kit::assets::IconName;
use gpui_kit::component::menu::{ContextMenu, ContextMenuExt as _};
use gpui_kit::{Div, Stateful};

use super::style::{card, row};
use fluxer_client::ChannelKind;

pub(in crate::components) fn channel_menu(
    element: Stateful<Div>,
    kind: ChannelKind,
) -> ContextMenu<Stateful<Div>> {
    element.context_menu(move |menu, _, _| {
        let menu = match kind {
            ChannelKind::Text | ChannelKind::Announcement => card(menu)
                .item(row("Mute channel", IconName::BellOff).disabled())
                .separator(),
            ChannelKind::Voice => card(menu),
            _ => return menu,
        };
        menu.item(row("Edit channel", IconName::Pencil).disabled())
            .item(row("Clone channel", IconName::CopyPlus).disabled())
            .separator()
            .item(row("Delete channel", IconName::Trash).danger().disabled())
    })
}
