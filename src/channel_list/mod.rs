mod category_header;
mod channel_icon;
mod channel_row;
mod direct_messages;
mod flat_row;
mod fold;
mod guild_header;
mod guild_view;
mod home;
mod live;
mod row_builder;
mod rows;
mod voice_member_row;
mod voice_row;

use std::collections::HashMap;
use std::sync::Arc;
#[cfg(test)]
use std::sync::atomic::{AtomicUsize, Ordering};

use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

pub(crate) use self::direct_messages::CloseDmRequested;
use self::flat_row::FlatRow;
use self::guild_view::GuildView;
use self::row_builder::LiveRows;
use crate::call::VoiceCall;
use crate::call::members::{VoiceMembers, VoiceMembersChanged};
use crate::members::profile_trigger::ProfileRequested;
use crate::prefetch::{self, Pointing};
use crate::shell::guild_rail::GuildSelected;
use crate::widgets::loadable::Loadable;
use fluxer_client::Media;
use fluxer_model::{Channel, ChannelId, ChannelKind, ChannelTree, PermissionOverwrite};
use guild_header::GuildHeader;
use lemon_state::DirectMessages;
use lemon_theme::motion;
use lemon_theme::motion::Glide;
use lemon_theme::tokens::{Radius, Tokens};

pub struct ChannelList {
    guild: Option<GuildView>,
    home: bool,
    direct_messages: DirectMessages,
    closing_dms: HashMap<ChannelId, Task<()>>,
    media: Media,
    selected_dm: Option<ChannelId>,
    restore_dm: Option<ChannelId>,
    voice: Entity<VoiceMembers>,
    call: Option<(Entity<VoiceCall>, Subscription)>,
    live_rows: LiveRows,
    glide: Glide,
    _voice_subscribed: Subscription,
    emoji_settings: bool,
    #[cfg(test)]
    render_count: Option<Arc<AtomicUsize>>,
}

#[derive(Clone, PartialEq)]
pub struct ChannelSelected {
    pub id: ChannelId,
    pub kind: ChannelKind,
    pub name: SharedString,
    pub bitrate: Option<i64>,
    pub overwrites: Arc<[PermissionOverwrite]>,
}

impl From<&Channel> for ChannelSelected {
    fn from(channel: &Channel) -> Self {
        Self {
            id: channel.id,
            kind: channel.kind,
            name: channel
                .name
                .as_deref()
                .or_else(|| channel.dm_recipient().map(fluxer_model::User::display_name))
                .unwrap_or_default()
                .to_owned()
                .into(),
            bitrate: channel.bitrate,
            overwrites: channel.permission_overwrites.clone().into(),
        }
    }
}

impl EventEmitter<ChannelSelected> for ChannelList {}

pub struct FriendsSelected;

impl EventEmitter<FriendsSelected> for ChannelList {}

impl EventEmitter<CloseDmRequested> for ChannelList {}

impl EventEmitter<ProfileRequested> for ChannelList {}

pub(crate) struct EmojiSettingsRequested;

impl EventEmitter<EmojiSettingsRequested> for ChannelList {}

impl EventEmitter<Pointing<ChannelId>> for ChannelList {}

impl ChannelList {
    pub fn new(voice: Entity<VoiceMembers>, media: Media, cx: &mut Context<Self>) -> Self {
        let voice_subscribed = cx.subscribe(&voice, |this, _, event: &VoiceMembersChanged, cx| {
            if this
                .guild
                .as_ref()
                .is_some_and(|guild| event.affects_guild(&guild.id))
                && this.rebuild_rows(cx)
            {
                cx.notify();
            }
        });
        Self {
            guild: None,
            home: false,
            direct_messages: DirectMessages::default(),
            closing_dms: HashMap::new(),
            media,
            selected_dm: None,
            restore_dm: None,
            _voice_subscribed: voice_subscribed,
            emoji_settings: false,
            voice,
            call: None,
            live_rows: HashMap::new(),
            glide: Glide::new(),
            #[cfg(test)]
            render_count: None,
        }
    }

    pub fn set_call(&mut self, call: Option<Entity<VoiceCall>>, cx: &mut Context<Self>) {
        self.live_rows.clear();
        self.call = call.map(|call| {
            let observed = cx.observe(&call, |this, _, cx| {
                if this.rebuild_rows(cx) {
                    cx.notify();
                }
            });
            (call, observed)
        });
        if self.rebuild_rows(cx) {
            cx.notify();
        }
    }

    pub(crate) fn set_emoji_settings(&mut self, shown: bool, cx: &mut Context<Self>) {
        if self.emoji_settings != shown {
            self.emoji_settings = shown;
            cx.notify();
        }
    }

    pub fn show_guild(
        &mut self,
        guild: &GuildSelected,
        tree: prefetch::Pending<Arc<ChannelTree>>,
        stale: Option<Arc<ChannelTree>>,
        restore: Option<ChannelId>,
        cx: &mut Context<Self>,
    ) {
        self.live_rows.clear();
        self.home = false;
        self.restore_dm = None;
        let channels = stale.map_or(Loadable::Loading, Loadable::Loaded);
        self.guild = Some(GuildView::new(guild, channels, restore));
        if let Some(guild) = &mut self.guild {
            let weak = cx.weak_entity();
            guild.list_state.set_scroll_handler(move |_, _, cx| {
                let weak = weak.clone();
                cx.defer(move |cx| {
                    let _ = weak.update(cx, |this, cx| this.sync_banner(cx));
                });
            });
        }
        self.load_channels(tree, cx);
        self.rebuild_rows(cx);
        self.try_restore(cx);
        cx.notify();
    }

    pub fn show_home(&mut self, cx: &mut Context<Self>) {
        if self.home {
            return;
        }
        self.live_rows.clear();
        self.guild = None;
        self.home = true;
        cx.notify();
    }

    fn sync_banner(&mut self, cx: &mut Context<Self>) {
        let Some(guild) = &mut self.guild else {
            return;
        };
        let top = guild.list_state.logical_scroll_top();
        let folded = top.item_ix > 0 || top.offset_in_item > px(0.);
        if guild.banner_folded != folded {
            guild.banner_folded = folded;
            cx.notify();
        }
    }

    fn try_restore(&mut self, cx: &mut Context<Self>) {
        let selection = {
            let Some(guild) = &mut self.guild else {
                return;
            };
            let Loadable::Loaded(tree) = &guild.channels else {
                return;
            };
            let Some(target) = guild.restore.take() else {
                return;
            };
            if guild.selected.is_some() {
                return;
            }
            tree.find(&target)
                .filter(|channel| channel.kind.has_messages())
                .map(ChannelSelected::from)
        };
        if let Some(selection) = selection {
            self.select(selection, cx);
        }
    }

    pub fn set_selected(&mut self, channel: Option<ChannelId>, cx: &mut Context<Self>) {
        self.restore_dm = None;
        let Some(guild) = &mut self.guild else {
            if self.home && self.selected_dm != channel {
                self.selected_dm = channel;
                cx.notify();
            }
            return;
        };
        if guild.selected == channel {
            return;
        }
        guild.restore = None;
        self.show_selected(channel, cx);
    }

    fn select(&mut self, channel: ChannelSelected, cx: &mut Context<Self>) {
        let Some(guild) = &mut self.guild else {
            if self.home && self.selected_dm.as_ref() != Some(&channel.id) {
                self.set_selected(Some(channel.id), cx);
                cx.emit(channel);
            }
            return;
        };
        guild.restore = None;
        if guild.selected.as_ref() == Some(&channel.id) {
            if channel.kind == ChannelKind::Voice {
                cx.emit(channel);
            }
            return;
        }
        self.show_selected(Some(channel.id), cx);
        cx.emit(channel);
    }

    fn show_selected(&mut self, channel: Option<ChannelId>, cx: &mut Context<Self>) {
        let Some(guild) = &mut self.guild else {
            return;
        };
        guild.selected = channel;
        if guild.collapsed.is_empty() {
            guild.mark_selected();
        } else {
            self.rebuild_rows(cx);
        }
        cx.notify();
    }
}

impl Render for ChannelList {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        #[cfg(test)]
        if let Some(counter) = &self.render_count {
            counter.fetch_add(1, Ordering::Relaxed);
        }
        self.drive_fold(window, cx);
        self.drive_voices(window, cx);
        let Some(guild) = &self.guild else {
            return div()
                .size_full()
                .when(self.home, |list| list.child(self.render_home(cx)));
        };
        let shown = motion::presence(
            SharedString::from(format!("channels-shown-{}", guild.id)),
            true,
            motion::QUICK,
            window,
            cx,
        )
        .unwrap_or(1.);
        let glide = self.glide.clone().scrolled_by(&guild.list_state);
        let body = self.render_body(guild, &glide, cx);
        let channels = glide.track(
            div().flex_1().min_h_0(),
            SharedString::from(format!("channels-glide-{}", guild.id)),
            guild.selected,
            Tokens::get(cx).radius(Radius::Control),
            cx,
            [body],
        );
        let mut header =
            GuildHeader::new(guild.name.clone(), guild.banner.clone()).folded(guild.banner_folded);
        if self.emoji_settings {
            let view = cx.weak_entity();
            header = header.emoji_settings(guild.id.to_string().into(), move |_, cx| {
                view.update(cx, |_, cx| cx.emit(EmojiSettingsRequested))
                    .ok();
            });
        }
        div()
            .size_full()
            .flex()
            .flex_col()
            .when(shown < 1., |list| list.opacity(shown))
            .child(header)
            .child(channels.id("channels"))
    }
}

#[cfg(test)]
mod bench;
#[cfg(test)]
mod tests;
