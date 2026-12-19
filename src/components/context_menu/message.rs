use gpui_kit::assets::IconName;
use gpui_kit::component::menu::{ContextMenu, ContextMenuExt as _, PopupMenu};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{ClipboardItem, Div, SharedString, Stateful};

use super::style::{card, row};

pub(in crate::components) fn message_menu(
    element: Stateful<Div>,
    text: SharedString,
) -> ContextMenu<Stateful<Div>> {
    element.context_menu(move |menu, _, _| message_items(card(menu), &text))
}

pub(super) fn message_items(menu: PopupMenu, text: &SharedString) -> PopupMenu {
    menu.item(row("Edit message", IconName::Pencil).disabled())
        .item(row("Reply", IconName::Reply).disabled())
        .item(row("Forward", IconName::Forward).disabled())
        .separator()
        .when(!text.is_empty(), |menu| {
            let text = text.clone();
            menu.item(row("Copy text", IconName::Copy).on_click(move |_, _, cx| {
                cx.write_to_clipboard(ClipboardItem::new_string(text.to_string()));
            }))
        })
        .item(row("Pin message", IconName::Pin).disabled())
        .separator()
        .item(row("Delete message", IconName::Trash).danger().disabled())
}
