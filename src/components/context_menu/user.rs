use gpui_kit::assets::IconName;
use gpui_kit::component::menu::{ContextMenu, ContextMenuExt as _};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{App, Div, Stateful, WeakEntity};

use super::style::{card, row};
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
        element.context_menu(move |menu, _, _| {
            card(menu)
                .when(show_watch_stream, |menu| {
                    menu.item(row("Watch stream", IconName::MonitorPlay).disabled())
                        .separator()
                })
                .item(row("View profile", IconName::CircleUser).disabled())
                .item(row("Message", IconName::MessageCircle).disabled())
                .item(row("Add friend", IconName::UserPlus).disabled())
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
