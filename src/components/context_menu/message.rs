use gpui_kit::component::menu::{ContextMenu, ContextMenuExt as _, PopupMenu, PopupMenuItem};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{ClipboardItem, Div, SharedString, Stateful};

pub(in crate::components) fn message_menu(
    element: Stateful<Div>,
    text: SharedString,
) -> ContextMenu<Stateful<Div>> {
    element.context_menu(move |menu, _, _| message_items(menu, &text))
}

pub(super) fn message_items(menu: PopupMenu, text: &SharedString) -> PopupMenu {
    menu.item(PopupMenuItem::new("Reply").disabled(true))
        .item(PopupMenuItem::new("Forward").disabled(true))
        .item(PopupMenuItem::new("Pin Message").disabled(true))
        .item(PopupMenuItem::new("Edit Message").disabled(true))
        .when(!text.is_empty(), |menu| {
            let text = text.clone();
            menu.item(PopupMenuItem::new("Copy Text").on_click(move |_, _, cx| {
                cx.write_to_clipboard(ClipboardItem::new_string(text.to_string()));
            }))
        })
        .item(PopupMenuItem::new("Delete Message").danger().disabled(true))
}
