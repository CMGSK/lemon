use gpui_kit::component::menu::{ContextMenu, ContextMenuExt as _, PopupMenuItem};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{App, Div, Stateful, Window};

use crate::api::{RelationshipKind, UserId};
use crate::app::Lemon;
use crate::components::chat::Author;

pub(in crate::components) struct UserMenu;

impl UserMenu {
    pub fn attach(element: Stateful<Div>, user: &Author) -> ContextMenu<Stateful<Div>> {
        Self::attach_with_stream(element, user, false)
    }

    pub fn attach_with_stream(
        element: Stateful<Div>,
        user: &Author,
        show_watch_stream: bool,
    ) -> ContextMenu<Stateful<Div>> {
        let user = user.id.clone();
        element.context_menu(move |menu, window, cx| {
            menu.when(show_watch_stream, |menu| {
                menu.item(PopupMenuItem::new("Watch Stream").disabled(true))
            })
            .item(PopupMenuItem::new("View Profile").disabled(true))
            .item(PopupMenuItem::new("Message").disabled(true))
            .when_some(Self::friend_item(&user, window, cx), |menu, item| {
                menu.item(item)
            })
        })
    }

    fn friend_item(user: &UserId, window: &Window, cx: &App) -> Option<PopupMenuItem> {
        let main = Lemon::main_view(window, cx)?;
        let friends = main.read(cx).friends_for(user)?;
        let label = match friends.read(cx).relationship_kind(user) {
            Some(RelationshipKind::Friend) => {
                return Some(PopupMenuItem::new("Already Friends").disabled(true));
            }
            Some(RelationshipKind::Outgoing) => {
                return Some(PopupMenuItem::new("Friend Request Sent").disabled(true));
            }
            Some(RelationshipKind::Incoming) => "Accept Friend Request",
            Some(RelationshipKind::Other) => return None,
            None => "Add Friend",
        };
        let busy = friends.read(cx).action_pending();
        let friends = friends.downgrade();
        let user = user.clone();
        Some(
            PopupMenuItem::new(label)
                .disabled(busy)
                .on_click(move |_, window, cx| {
                    friends
                        .update(cx, |friends, cx| friends.request_friend(&user, window, cx))
                        .ok();
                }),
        )
    }
}
