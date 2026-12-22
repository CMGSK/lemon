use std::time::Instant;

use gpui_kit::*;

use super::MainView;
use crate::community_settings::{Access, Community, CommunitySettings, EmojiPage};
use crate::settings::overlay::{Page, ProfileSource, SettingsOverlay};
use fluxer_model::Permissions;
use lemon_components::overlay::PageCover;

impl MainView {
    fn emote_permissions(&self, cx: &App) -> (bool, bool) {
        let Some(guild) = &self.guild else {
            return (false, false);
        };
        let directory = self.directory.read(cx);
        let owner = guild
            .owner_id
            .as_ref()
            .or_else(|| directory.owner_id(&guild.id));
        let permissions = self.roles.as_ref().map_or_else(
            || guild.permissions.unwrap_or_default(),
            |roles| {
                roles.read(cx).roles().guild_permissions(
                    &guild.id,
                    directory.member_roles(&guild.id, &self.me.id),
                    guild.permissions,
                )
            },
        );
        let admin = owner == Some(&self.me.id) || permissions.contains(Permissions::ADMINISTRATOR);
        (
            admin || permissions.contains(Permissions::CREATE_EXPRESSIONS),
            admin || permissions.contains(Permissions::MANAGE_EXPRESSIONS),
        )
    }

    pub(super) fn sync_emote_menu(&self, cx: &mut Context<Self>) {
        let (create, manage) = self.emote_permissions(cx);
        self.channels.update(cx, |channels, cx| {
            channels.set_emoji_settings(create || manage, cx);
        });
    }

    pub(super) fn open_community_settings(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let (create, manage) = self.emote_permissions(cx);
        let Some((guild, emotes)) = self.guild.as_ref().zip(self.emotes.clone()) else {
            return;
        };
        if !create && !manage {
            return;
        }
        let community = Community {
            name: guild.name.clone(),
            icon: guild.icon.clone(),
        };
        let limits = self.limits.emoji(&guild.id);
        let (session, me) = (self.session.clone(), self.me.id);
        let access = Access { create, manage };
        let emoji = cx.new(|cx| EmojiPage::new(emotes, session, me, access, limits, window, cx));
        if self
            .show_overlay(window, cx, |focus, _, cx| {
                CommunitySettings::new(focus, community, emoji, cx)
            })
            .is_some()
        {
            self.page_cover = Some(PageCover::cover(Instant::now()));
        }
    }

    pub(super) fn open_settings(
        &mut self,
        page: Page,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let user = self.me.clone();
        let sign_out = self.sign_out.clone();
        let profile = self.guild.as_ref().map(|guild| ProfileSource {
            pending: self.lookahead.profile(Some(&guild.id), &user.id),
            media: self.session.media().clone(),
            guild: guild.id,
            presence: self
                .members
                .as_ref()
                .and_then(|members| members.view.read(cx).presence(&user.id)),
        });
        if self
            .show_overlay(window, cx, |focus, window, cx| {
                SettingsOverlay::new(focus, user, sign_out, profile, page, window, cx)
            })
            .is_some()
        {
            self.page_cover = Some(PageCover::cover(Instant::now()));
        }
    }
}
