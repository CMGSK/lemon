use gpui_kit::component::menu::{ContextMenu, ContextMenuExt as _, PopupMenuItem};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{Div, Stateful};

use crate::components::chat::Author;

pub(in crate::components) struct UserMenu;

impl UserMenu {
    pub fn attach(element: Stateful<Div>, user: &Author) -> ContextMenu<Stateful<Div>> {
        Self::attach_with_stream(element, user, false)
    }

    pub fn attach_with_stream(
        element: Stateful<Div>,
        _user: &Author,
        show_watch_stream: bool,
    ) -> ContextMenu<Stateful<Div>> {
        element.context_menu(move |menu, _, _| {
            menu.when(show_watch_stream, |menu| {
                menu.item(PopupMenuItem::new("Watch Stream").disabled(true))
            })
            .item(PopupMenuItem::new("View Profile").disabled(true))
            .item(PopupMenuItem::new("Message").disabled(true))
            .item(PopupMenuItem::new("Add Friend").disabled(true))
        })
    }
}
