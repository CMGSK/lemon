//! One person in the friends pane: who they are, where they stand, and what
//! can be done about it.

use gpui_kit::assets::IconName;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use crate::api::RelationshipKind;
use crate::components::ClickHandler;
use crate::components::chat::Author;
use crate::components::context_menu::UserMenu;
use crate::components::emoji_text::EmojiText;
use crate::components::main_view::MainView;
use crate::components::presence::Presence;
use crate::components::presence_avatar::PresenceAvatar;
use crate::components::profile_trigger::{ProfileHandler, opens_profile};
use crate::design::motion::HoverFade;
use crate::design::surface::{Tip as _, icon_button};
use crate::design::tokens::{Radius, Tokens};

const ROW_HEIGHT: f32 = 56.;
const AVATAR: f32 = 36.;

#[derive(IntoElement)]
pub(super) struct FriendRow {
    author: Author,
    kind: RelationshipKind,
    presence: Presence,
    /// Whether a request is out, which holds every action back.
    busy: bool,
    on_profile: ProfileHandler,
    on_accept: ClickHandler,
    on_remove: ClickHandler,
}

impl FriendRow {
    pub fn new(
        author: Author,
        kind: RelationshipKind,
        presence: Presence,
        on_profile: ProfileHandler,
    ) -> Self {
        Self {
            author,
            kind,
            presence,
            busy: false,
            on_profile,
            on_accept: Box::new(|_, _, _| {}),
            on_remove: Box::new(|_, _, _| {}),
        }
    }

    pub fn busy(mut self, busy: bool) -> Self {
        self.busy = busy;
        self
    }

    pub fn on_accept(
        mut self,
        handler: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.on_accept = Box::new(handler);
        self
    }

    pub fn on_remove(
        mut self,
        handler: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.on_remove = Box::new(handler);
        self
    }

    fn status(&self) -> &'static str {
        match self.kind {
            RelationshipKind::Incoming => "Wants to be friends",
            RelationshipKind::Outgoing => "Request sent",
            _ => self.presence.label(),
        }
    }
}

impl RenderOnce for FriendRow {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let id = SharedString::from(format!("friend-{}", self.author.id.as_str()));
        let fade = HoverFade::new(ElementId::Name(id.clone()), window, cx);
        let t = Tokens::get(cx);
        let status = self.status();
        let offline = self.kind == RelationshipKind::Friend && self.presence == Presence::Offline;
        let who = div()
            .id("who")
            .flex()
            .flex_1()
            .min_w_0()
            .items_center()
            .gap(px(12.))
            .child(PresenceAvatar::new(
                self.author.name.clone(),
                self.author.avatar.clone(),
                self.presence,
                px(AVATAR),
                t.sheet.opacity(1.),
            ))
            .child(
                div()
                    .flex()
                    .flex_col()
                    .min_w_0()
                    .child(
                        div()
                            .truncate()
                            .text_size(px(14.5))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(t.ink)
                            .child(EmojiText::new(self.author.name.clone())),
                    )
                    .child(
                        div()
                            .truncate()
                            .text_size(px(12.5))
                            .text_color(t.ink_muted)
                            .child(status),
                    ),
            );
        let who = opens_profile(who, self.author.clone(), self.on_profile);
        let action = |id: &'static str, icon: IconName, tip: &'static str, enabled: bool| {
            icon_button(id, icon, cx)
                .tip(tip)
                .when(!enabled, |button| button.opacity(0.4).cursor_default())
        };
        let busy = self.busy;
        let (on_accept, on_remove) = (self.on_accept, self.on_remove);
        let actions = div()
            .flex()
            .flex_none()
            .items_center()
            .gap(px(2.))
            .map(|actions| match self.kind {
                RelationshipKind::Friend => actions.when_some(
                    MainView::message_action(&self.author.id, cx),
                    |actions, message| {
                        actions.child(
                            action("message", IconName::MessageCircle, "Message", true)
                                .on_click(message),
                        )
                    },
                ),
                RelationshipKind::Incoming => actions.child(
                    action("accept", IconName::Check, "Accept", !busy)
                        .when(!busy, |button| button.on_click(on_accept)),
                ),
                _ => actions,
            })
            .when(self.kind != RelationshipKind::Other, |actions| {
                let (icon, tip) = match self.kind {
                    RelationshipKind::Incoming => (IconName::X, "Decline"),
                    RelationshipKind::Outgoing => (IconName::X, "Cancel request"),
                    _ => (IconName::UserMinus, "Remove friend"),
                };
                actions.child(
                    action("remove", icon, tip, !busy)
                        .when(!busy, |button| button.on_click(on_remove)),
                )
            });
        let row = div()
            .id(id)
            .flex()
            .items_center()
            .h(px(ROW_HEIGHT))
            .px(px(10.))
            .gap(px(8.))
            .rounded(t.radius(Radius::Control))
            .bg(fade.fill(t.hover))
            // Offline friends recede, and come back while pointed at.
            .when(offline, |row| row.opacity(0.55 + 0.45 * fade.amount))
            .child(who)
            .child(actions);
        UserMenu::attach(fade.track(row, None), &self.author)
    }
}
