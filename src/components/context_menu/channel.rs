use gpui_kit::component::menu::{ContextMenu, ContextMenuExt as _, PopupMenuItem};
use gpui_kit::{Div, Stateful};

use crate::api::ChannelKind;

pub(in crate::components) fn channel_menu(
    element: Stateful<Div>,
    kind: ChannelKind,
) -> ContextMenu<Stateful<Div>> {
    element.context_menu(move |menu, _, _| {
        let menu = match kind {
            ChannelKind::Text | ChannelKind::Announcement => {
                menu.item(PopupMenuItem::new("Mute Channel").disabled(true))
            }
            ChannelKind::Voice => menu,
            _ => return menu,
        };
        menu.item(PopupMenuItem::new("Edit Channel").disabled(true))
            .item(PopupMenuItem::new("Clone Channel").disabled(true))
            .item(PopupMenuItem::new("Delete Channel").danger().disabled(true))
    })
}
