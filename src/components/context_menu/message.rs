use gpui_kit::component::menu::{ContextMenu, ContextMenuExt as _, PopupMenuItem};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{ClipboardItem, Div, SharedString, Stateful};

pub(in crate::components) fn message_menu(
    element: Stateful<Div>,
    text: SharedString,
) -> ContextMenu<Stateful<Div>> {
    element.context_menu(move |menu, _, _| {
        menu.when(!text.is_empty(), |menu| {
            let text = text.clone();
            menu.item(PopupMenuItem::new("Copy Text").on_click(move |_, _, cx| {
                cx.write_to_clipboard(ClipboardItem::new_string(text.to_string()));
            }))
        })
    })
}
