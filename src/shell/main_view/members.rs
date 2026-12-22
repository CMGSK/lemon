use gpui_kit::assets::IconName;
use gpui_kit::*;

use super::MainView;
use crate::members::guild_roles::GuildRoles;
use crate::members::member_list::{MemberListView, MemberRangesChanged};
use crate::settings::AppSettings;
use fluxer_model::GuildId;
use lemon_components::button::IconButton;
use lemon_components::pane::PaneHeader;

pub(super) struct GuildMembers {
    pub(super) view: Entity<MemberListView>,
    _subscriptions: [Subscription; 2],
}

impl MainView {
    pub(super) fn guild_members(
        &self,
        guild: &GuildId,
        roles: Entity<GuildRoles>,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> GuildMembers {
        let session = self.session.clone();
        let view = cx.new(|cx| MemberListView::new(session, *guild, roles, cx));
        let ranges = cx.subscribe(&view, |this, _, event: &MemberRangesChanged, cx| {
            if this.members_open
                && let Some(chat) = this.shown_chat()
                && chat.read(cx).channel_id() == &event.0
            {
                this.gateway
                    .subscribe_members(Some((event.0, event.1.clone())));
            }
        });
        let profile = cx.subscribe_in(&view, window, Self::open_profile);
        GuildMembers {
            view,
            _subscriptions: [ranges, profile],
        }
    }

    pub(super) fn show_members(&self, cx: &mut Context<Self>) {
        if let (Some(chat), Some(members)) = (self.shown_chat(), &self.members) {
            let id = *chat.read(cx).channel_id();
            members
                .view
                .update(cx, |members, cx| members.show_channel(id, cx));
        }
    }

    pub(super) fn hide_members(&self, cx: &mut Context<Self>) {
        self.gateway.subscribe_members(None);
        if let Some(members) = &self.members {
            members.view.update(cx, |members, _| members.hide());
        }
    }

    fn toggle_members(&mut self, cx: &mut Context<Self>) {
        self.members_open = !self.members_open;
        let members_open = self.members_open;
        AppSettings::update(cx, |s| s.members_open = members_open);
        if self.members_open {
            self.show_members(cx);
        } else {
            self.gateway.subscribe_members(None);
            if let Some(members) = &self.members {
                members.view.update(cx, |members, _| members.pause());
            }
        }
        let open = self.members_open && self.shown_chat().is_some();
        self.member_drawer
            .update(cx, |drawer, cx| drawer.set_open(open, false, cx));
        cx.notify();
    }

    pub(super) fn chat_header(&self, name: SharedString, cx: &mut Context<Self>) -> PaneHeader {
        if self.guild.is_none() {
            return PaneHeader::new(IconName::MessageCircle, name);
        }
        let tooltip = if self.members_open {
            "Hide member list"
        } else {
            "Show member list"
        };
        let members = IconButton::new("toggle-members", IconName::Users, tooltip)
            .active(self.members_open)
            .on_click(cx.listener(|this, _, _, cx| this.toggle_members(cx)));
        PaneHeader::new(IconName::Hash, name).tool(members)
    }
}
