use gpui_kit::component::menu::{ContextMenu, ContextMenuExt as _, PopupMenuItem};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{App, Div, Stateful, WeakEntity};

use crate::api::{RelationshipKind, UserId};
use crate::components::chat::Author;
use crate::components::friends::FriendsView;

#[derive(Clone)]
pub(in crate::components) struct UserMenu {
    me: UserId,
    friends: WeakEntity<FriendsView>,
}

impl UserMenu {
    pub fn new(me: UserId, friends: WeakEntity<FriendsView>) -> Self {
        Self { me, friends }
    }

    pub fn attach(&self, element: Stateful<Div>, user: &Author) -> ContextMenu<Stateful<Div>> {
        self.attach_with_stream(element, user, false)
    }

    pub fn attach_with_stream(
        &self,
        element: Stateful<Div>,
        user: &Author,
        show_watch_stream: bool,
    ) -> ContextMenu<Stateful<Div>> {
        let actions = self.clone();
        let user = user.id.clone();
        element.context_menu(move |menu, _, cx| {
            menu.when(show_watch_stream, |menu| {
                menu.item(PopupMenuItem::new("Watch Stream").disabled(true))
            })
            .item(PopupMenuItem::new("View Profile").disabled(true))
            .item(PopupMenuItem::new("Message").disabled(true))
            .when_some(actions.friend_item(&user, cx), |menu, item| menu.item(item))
        })
    }

    fn friend_item(&self, user: &UserId, cx: &App) -> Option<PopupMenuItem> {
        if user == &self.me {
            return None;
        }
        let friends = self.friends.upgrade()?;
        let friends = friends.read(cx);
        let label = match friends.relationship_kind(user) {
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
        let busy = friends.action_pending();
        let friends = self.friends.clone();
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
