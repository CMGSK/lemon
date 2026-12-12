use gpui_kit::component::menu::{ContextMenu, ContextMenuExt as _, PopupMenuItem};
use gpui_kit::{Div, Stateful, WeakEntity};

use crate::components::chat::Author;
use crate::components::main_view::MainView;

#[allow(unused)]
#[derive(Clone)]
pub(in crate::components) struct UserMenu(pub WeakEntity<MainView>);

impl UserMenu {
    pub fn attach(&self, element: Stateful<Div>, _user: &Author) -> ContextMenu<Stateful<Div>> {
        element.context_menu(move |menu, _, _| {
            menu.item(PopupMenuItem::new("View Profile").disabled(true))
                .item(PopupMenuItem::new("Message").disabled(true))
                .item(PopupMenuItem::new("Add Friend").disabled(true))
        })
    }
}
