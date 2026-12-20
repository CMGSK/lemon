mod category_header;
mod channel_icon;
mod channel_row;
mod fold;
mod guild_header;
mod home;
mod voice_member_row;

use std::cmp::Reverse;
use std::collections::{HashMap, HashSet};
use std::ops::Range;
use std::sync::Arc;
#[cfg(test)]
use std::sync::atomic::{AtomicUsize, Ordering};

use gpui_kit::assets::IconName;
use gpui_kit::component::{WindowExt as _, notification::Notification, spinner::Spinner};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use crate::api::{
    Channel, ChannelId, ChannelKind, ChannelTree, GuildId, Media, MessageId, PermissionOverwrite,
    Session, UserId,
};
use crate::components::friends::Friends;
use crate::components::guild_rail::GuildSelected;
use crate::components::loadable::Loadable;
use crate::components::presence::Presence;
use crate::components::presence_avatar::PresenceAvatar;
use crate::components::profile_trigger::{ProfileHandler, ProfileRequested, emit_from};
use crate::components::smooth_scroll::SmoothScroll;
use crate::components::voice_members::{VoiceMember, VoiceMembers, VoiceMembersChanged};
use crate::design::glide::Glide;
use crate::design::motion;
use crate::design::surface::{Tip as _, plain_button_sized};
use crate::design::tokens::{Radius, Tokens};
use crate::prefetch::{self, Pointing};
use crate::runtime::spawn_request;
use crate::voice::{CallState, VoiceCall};
use category_header::CategoryHeader;
use channel_row::{ChannelRow, ROW_GAP, ROW_HOVER_GROUP};
use fold::Fold;
use guild_header::GuildHeader;
use home::HomeSidebar;
use voice_member_row::{LiveVoiceMemberRow, VoiceMemberRow};

pub struct ChannelList {
    guild: Option<GuildView>,
    home: bool,
    direct_messages: HashMap<ChannelId, Channel>,
    closing_dms: HashMap<ChannelId, Task<()>>,
    media: Media,
    selected_dm: Option<ChannelId>,
    voice: Entity<VoiceMembers>,
    call: Option<(Entity<VoiceCall>, Subscription)>,
    /// Isolated leaf views for members in our currently joined voice channel so
    /// 5–20 Hz speaking updates never re-render `ChannelList`.
    live_rows: HashMap<SharedString, Entity<LiveVoiceMemberRow>>,
    /// Kept across renders: `list()` may reuse a row it already built, and
    /// that row must still mark this glide.
    glide: Glide,
    _voice_subscribed: Subscription,
    emoji_settings: bool,
    #[cfg(test)]
    render_count: Option<Arc<AtomicUsize>>,
}

struct GuildView {
    id: GuildId,
    name: SharedString,
    banner: Option<SharedString>,
    channels: Loadable<Arc<ChannelTree>>,
    selected: Option<ChannelId>,
    /// Channel to reopen once `channels` finishes loading, if the user hasn't
    /// clicked something else first.
    restore: Option<ChannelId>,
    collapsed: HashSet<usize>,
    /// Cached flattened visible rows rendered lazily via `list(list_state)`.
    rows: Vec<FlatRow>,
    list_state: ListState,
    /// The channels have scrolled off the top, so the banner folds away.
    banner_folded: bool,
    /// A category opening or closing.
    fold: Option<Fold>,
    _load: Option<Task<()>>,
}

impl GuildView {
    /// The flat rows under category `index`, up to the next category.
    fn category_rows(&self, index: usize) -> Range<usize> {
        let is_header = |row: &FlatRow, at: Option<usize>| matches!(row, FlatRow::Category { index, .. } if at.is_none_or(|at| *index == at));
        let Some(header) = self.rows.iter().position(|row| is_header(row, Some(index))) else {
            return 0..0;
        };
        let start = header + 1;
        let end = self.rows[start..]
            .iter()
            .position(|row| is_header(row, None))
            .map_or(self.rows.len(), |offset| start + offset);
        start..end
    }
}

enum FlatRow {
    Category {
        index: usize,
        name: SharedString,
        collapsed: bool,
    },
    Channel {
        id: ChannelId,
        element_id: SharedString,
        kind: ChannelKind,
        name: SharedString,
        bitrate: Option<i64>,
        overwrites: Arc<[PermissionOverwrite]>,
        selected: bool,
    },
    /// Someone in our joined call. The row observes `SpeakingState` itself
    /// without dirtying `ChannelList`.
    LiveVoiceMember(Entity<LiveVoiceMemberRow>),
    /// Someone in another voice channel we haven't joined.
    VoiceMember(VoiceMember),
}

impl FlatRow {
    /// The row's full height with its gap, for rows a fold can shrink.
    fn height(&self) -> f32 {
        ROW_GAP
            + match self {
                FlatRow::Category { .. } | FlatRow::Channel { .. } => channel_row::ROW_HEIGHT,
                FlatRow::LiveVoiceMember(_) | FlatRow::VoiceMember(_) => {
                    voice_member_row::ROW_HEIGHT
                }
            }
    }

    /// Whether `self` and `other` render identically in `ChannelList`'s list
    /// without re-splicing. `LiveVoiceMember` rows sync and notify themselves
    /// directly, so matching entity ids means the outer list row is unchanged.
    fn same(&self, other: &Self) -> bool {
        match (self, other) {
            (
                Self::Category {
                    index: a_idx,
                    name: a_name,
                    collapsed: a_col,
                },
                Self::Category {
                    index: b_idx,
                    name: b_name,
                    collapsed: b_col,
                },
            ) => a_idx == b_idx && a_name == b_name && a_col == b_col,
            (
                Self::Channel {
                    id: a_id,
                    kind: a_kind,
                    name: a_name,
                    bitrate: a_br,
                    selected: a_sel,
                    ..
                },
                Self::Channel {
                    id: b_id,
                    kind: b_kind,
                    name: b_name,
                    bitrate: b_br,
                    selected: b_sel,
                    ..
                },
            ) => {
                a_id == b_id
                    && a_kind == b_kind
                    && a_name == b_name
                    && a_br == b_br
                    && a_sel == b_sel
            }
            (Self::LiveVoiceMember(a), Self::LiveVoiceMember(b)) => a.entity_id() == b.entity_id(),
            (Self::VoiceMember(a), Self::VoiceMember(b)) => {
                a.connection_id == b.connection_id
                    && a.muted == b.muted
                    && a.deafened == b.deafened
                    && a.streaming == b.streaming
                    && a.author.name == b.author.name
                    && a.author.avatar == b.author.avatar
            }
            _ => false,
        }
    }
}

#[derive(Clone)]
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
            id: channel.id.clone(),
            kind: channel.kind,
            name: channel
                .name
                .as_deref()
                .or_else(|| channel.dm_recipient().map(crate::api::User::display_name))
                .unwrap_or_default()
                .to_owned()
                .into(),
            bitrate: channel.bitrate,
            overwrites: channel.permission_overwrites.clone().into(),
        }
    }
}

fn dm_activity(channel: &Channel) -> u64 {
    channel
        .last_message_id
        .as_ref()
        .map_or_else(|| channel.id.as_str(), MessageId::as_str)
        .parse()
        .unwrap_or_default()
}

impl EventEmitter<ChannelSelected> for ChannelList {}

/// The Friends row in the Home sidebar was clicked.
pub struct FriendsSelected;

impl EventEmitter<FriendsSelected> for ChannelList {}

pub(super) struct CloseDmRequested(ChannelId);

impl EventEmitter<CloseDmRequested> for ChannelList {}

impl EventEmitter<ProfileRequested> for ChannelList {}

pub(super) struct EmojiSettingsRequested;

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
            direct_messages: HashMap::new(),
            closing_dms: HashMap::new(),
            media,
            selected_dm: None,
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

    pub(super) fn set_emoji_settings(&mut self, shown: bool, cx: &mut Context<Self>) {
        if self.emoji_settings != shown {
            self.emoji_settings = shown;
            cx.notify();
        }
    }

    /// Shows `guild`'s channels from `tree`, or from `stale`, its last
    /// known channels, while `tree` is on its way. If `restore` is set, opens
    /// that text channel once the channels load unless the user picks another.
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
        self.guild = Some(GuildView {
            id: guild.id.clone(),
            name: guild.name.clone(),
            banner: guild.banner.clone(),
            channels: stale.map_or(Loadable::Loading, Loadable::Loaded),
            selected: None,
            restore,
            collapsed: HashSet::new(),
            rows: Vec::new(),
            list_state: ListState::new(0, ListAlignment::Top, px(200.)),
            banner_folded: false,
            fold: None,
            _load: None,
        });
        let load = prefetch::deliver(self, tree, cx, |this, result, cx| {
            let Some(guild) = &mut this.guild else {
                return;
            };
            match result {
                Ok(tree) => guild.channels = Loadable::Loaded(tree),
                // Channels already shown stay over an error.
                Err(_) if matches!(guild.channels, Loadable::Loaded(_)) => return,
                Err(error) => guild.channels = Loadable::Failed(error),
            }
            this.rebuild_rows(cx);
            this.try_restore(cx);
            cx.notify();
        });
        if let Some(guild) = &mut self.guild {
            guild._load = load;
            let weak = cx.weak_entity();
            guild.list_state.set_scroll_handler(move |_, _, cx| {
                let weak = weak.clone();
                cx.defer(move |cx| {
                    let _ = weak.update(cx, |this, cx| this.sync_banner(cx));
                });
            });
        }
        self.rebuild_rows(cx);
        self.try_restore(cx);
        cx.notify();
    }

    /// Leaves the open guild for Home.
    pub fn show_home(&mut self, cx: &mut Context<Self>) {
        if self.home {
            return;
        }
        self.live_rows.clear();
        self.guild = None;
        self.home = true;
        cx.notify();
    }

    pub(super) fn sync_dms(&mut self, snapshot: Vec<Channel>, cx: &mut Context<Self>) {
        self.direct_messages = snapshot
            .into_iter()
            .filter(|channel| channel.dm_recipient().is_some())
            .map(|channel| (channel.id.clone(), channel))
            .collect();
        if self.home {
            cx.notify();
        }
    }

    pub(super) fn upsert_dm(&mut self, mut channel: Channel, cx: &mut Context<Self>) {
        if channel.dm_recipient().is_none() {
            return;
        }
        if let Some(old) = self.direct_messages.get(&channel.id)
            && dm_activity(old) > dm_activity(&channel)
        {
            channel.last_message_id = old.last_message_id.clone();
        }
        self.direct_messages.insert(channel.id.clone(), channel);
        if self.home {
            cx.notify();
        }
    }

    pub(super) fn close_dm(
        &mut self,
        request: &CloseDmRequested,
        session: Session,
        window: &Window,
        cx: &mut Context<Self>,
    ) {
        let id = &request.0;
        if !self.direct_messages.contains_key(id) || self.closing_dms.contains_key(id) {
            return;
        }
        let (channel, closing) = (id.clone(), id.clone());
        let task = spawn_request(
            window,
            cx,
            async move { session.close_direct_message(&channel).await },
            move |this, result, window, cx| match result {
                Ok(()) => this.remove_dm(&closing, cx),
                Err(error) => {
                    this.closing_dms.remove(&closing);
                    window.push_notification(
                        Notification::error(format!("Couldn't close direct message: {error}")),
                        cx,
                    );
                    cx.notify();
                }
            },
        );
        self.closing_dms.insert(id.clone(), task);
        cx.notify();
    }

    pub(super) fn remove_dm(&mut self, id: &ChannelId, cx: &mut Context<Self>) {
        self.closing_dms.remove(id);
        if self.direct_messages.remove(id).is_some() && self.home {
            if self.selected_dm.as_ref() == Some(id) {
                self.set_selected(None, cx);
                cx.emit(FriendsSelected);
            }
            cx.notify();
        }
    }

    pub(super) fn direct_message_with(&self, user: &UserId) -> Option<ChannelSelected> {
        self.direct_messages
            .values()
            .find(|channel| {
                channel
                    .dm_recipient()
                    .is_some_and(|recipient| &recipient.id == user)
            })
            .map(ChannelSelected::from)
    }

    pub(super) fn dm_activity(
        &mut self,
        id: &ChannelId,
        message: &MessageId,
        cx: &mut Context<Self>,
    ) {
        if let Some(dm) = self.direct_messages.get_mut(id)
            && message
                .as_str()
                .parse::<u64>()
                .is_ok_and(|id| id > dm_activity(dm))
        {
            dm.last_message_id = Some(message.clone());
            if self.home {
                cx.notify();
            }
        }
    }

    pub(super) fn refresh_presences(&self, cx: &mut Context<Self>) {
        if self.home && !self.direct_messages.is_empty() {
            cx.notify();
        }
    }

    fn render_home(&self, cx: &Context<Self>) -> HomeSidebar {
        let friends = Friends::shared(cx);
        let ring = Tokens::get(cx).sheet.opacity(1.);
        let mut messages: Vec<_> = self.direct_messages.values().collect();
        messages
            .sort_unstable_by_key(|channel| (Reverse(dm_activity(channel)), channel.id.as_str()));
        let rows = messages.into_iter().filter_map(|channel| {
            let recipient = channel.dm_recipient()?;
            let selection = ChannelSelected::from(channel);
            let id = SharedString::from(channel.id.as_str().to_owned());
            let at = selection.id.clone();
            let closing = self.closing_dms.contains_key(&channel.id);
            let close = channel.id.clone();
            let presence = friends
                .as_ref()
                .and_then(|friends| friends.read(cx).presence(&recipient.id))
                .unwrap_or(Presence::Offline);
            let avatar = PresenceAvatar::new(
                selection.name.clone(),
                self.media.avatar(recipient).map(Into::into),
                presence,
                px(28.),
                ring,
            );
            let t = Tokens::get(cx);
            let button = plain_button_sized("close-dm", IconName::X, 14., cx)
                .invisible()
                .group_hover(ROW_HOVER_GROUP, |button| button.visible())
                .hover(move |button| button.bg(t.hover).text_color(t.danger))
                .tip("Close direct message")
                .when(closing, |button| button.opacity(0.4).cursor_default())
                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                .on_click(cx.listener(move |_, _, _, cx| {
                    cx.stop_propagation();
                    if !closing {
                        cx.emit(CloseDmRequested(close.clone()));
                    }
                }));
            Some(
                ChannelRow::new(id, selection.kind, selection.name.clone())
                    .leading(avatar)
                    .trailing(button)
                    .selected(
                        (self.selected_dm.as_ref() == Some(&channel.id))
                            .then(|| self.glide.clone()),
                    )
                    .on_click(cx.listener(move |this, _, _, cx| this.select(selection.clone(), cx)))
                    .on_hover(cx.listener(move |_, entered: &bool, _, cx| {
                        cx.emit(Pointing {
                            at: at.clone(),
                            entered: *entered,
                        })
                    }))
                    .into_any_element(),
            )
        });
        HomeSidebar {
            friends: self.selected_dm.is_none(),
            empty: self.direct_messages.is_empty(),
            conversations: self
                .glide
                .clone()
                .track(
                    div(),
                    "home-glide",
                    &self.selected_dm,
                    Tokens::get(cx).radius(Radius::Control),
                    cx,
                    rows,
                )
                .into_any_element(),
            on_friends: Box::new(cx.listener(|_, _, _, cx| cx.emit(FriendsSelected))),
        }
    }

    /// Folds the banner once the channels leave the top and opens it when
    /// they return. Rebuilds the list only when that flips.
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
                .filter(|channel| {
                    matches!(channel.kind, ChannelKind::Text | ChannelKind::Announcement)
                })
                .map(ChannelSelected::from)
        };
        if let Some(selection) = selection {
            self.select(selection, cx);
        }
    }

    /// Syncs the highlighted channel when the active pane changes outside a
    /// sidebar click (e.g. leaving a call or returning to a call from the
    /// floating call bar), without re-emitting `ChannelSelected`.
    pub fn set_selected(&mut self, channel: Option<ChannelId>, cx: &mut Context<Self>) {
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
        let previous = std::mem::replace(&mut guild.selected, channel.clone());
        let any_collapsed = !guild.collapsed.is_empty();
        if any_collapsed {
            self.rebuild_rows(cx);
        } else {
            for row in &mut guild.rows {
                if let FlatRow::Channel { id, selected, .. } = row {
                    if previous.as_ref() == Some(id) {
                        *selected = false;
                    }
                    if channel.as_ref() == Some(id) {
                        *selected = true;
                    }
                }
            }
        }
        cx.notify();
    }

    fn select(&mut self, channel: ChannelSelected, cx: &mut Context<Self>) {
        let Some(guild) = &mut self.guild else {
            if self.home && self.selected_dm.as_ref() != Some(&channel.id) {
                self.set_selected(Some(channel.id.clone()), cx);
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
        let previous = guild.selected.replace(channel.id.clone());
        let any_collapsed = !guild.collapsed.is_empty();
        if any_collapsed {
            // A collapsed category keeps its selected channel visible, so the
            // visible row set may change when selection moves.
            self.rebuild_rows(cx);
        } else {
            // Fast path: flip the `selected` flag on at most two rows without
            // rebuilding the list or resetting measured item heights.
            for row in &mut guild.rows {
                if let FlatRow::Channel { id, selected, .. } = row {
                    if previous.as_ref() == Some(id) {
                        *selected = false;
                    } else if *id == channel.id {
                        *selected = true;
                    }
                }
            }
        }
        cx.emit(channel);
        cx.notify();
    }

    /// Opening adds the rows at once and grows them in. Closing keeps them
    /// while they shrink away, and `drive_fold` drops them after.
    fn toggle_category(&mut self, index: usize, cx: &mut Context<Self>) {
        let Some(guild) = &mut self.guild else {
            return;
        };
        let opening = guild.collapsed.remove(&index);
        if opening {
            self.rebuild_rows(cx);
        } else {
            // Settle a running fold first. The rows stay until this one ends,
            // so the category counts as collapsed only after the rebuild.
            if guild.fold.take().is_some() {
                self.rebuild_rows(cx);
            }
            if let Some(guild) = &mut self.guild {
                guild.collapsed.insert(index);
            }
        }
        let Some(guild) = &mut self.guild else {
            return;
        };
        let rows = guild.category_rows(index);
        if let Some(FlatRow::Category { collapsed, .. }) = rows
            .start
            .checked_sub(1)
            .and_then(|header| guild.rows.get_mut(header))
        {
            *collapsed = !opening;
        }
        guild.fold = Some(Fold::new(rows, opening));
        cx.notify();
    }

    /// Re-lays out a running fold's rows each frame, and drops a closed
    /// category's rows once they have shrunk away.
    fn drive_fold(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(guild) = &mut self.guild else {
            return;
        };
        let Some(fold) = &guild.fold else {
            return;
        };
        let header = fold.rows.start.saturating_sub(1);
        guild.list_state.remeasure_items(header..fold.rows.end);
        if fold.progress(window, cx) < 1. {
            return;
        }
        let closed = !fold.opening;
        guild.fold = None;
        if closed {
            self.rebuild_rows(cx);
        }
    }

    /// Rebuilds flattened rows and splices only the changed range in
    /// `ListState`. Returns `true` if `ChannelList` itself needs a re-render.
    fn rebuild_rows(&mut self, cx: &mut Context<Self>) -> bool {
        let Some(guild) = &mut self.guild else {
            self.live_rows.clear();
            return false;
        };
        // Rows move under a running fold, so it ends here.
        guild.fold = None;
        let Loadable::Loaded(tree) = &guild.channels else {
            let old_len = guild.list_state.item_count();
            guild.rows.clear();
            self.live_rows.clear();
            if old_len > 0 {
                guild.list_state.splice(0..old_len, 0);
                return true;
            }
            return false;
        };

        let call = self.call.as_ref().map(|(call, _)| call.clone());
        let on_profile = emit_from(cx.weak_entity());
        let selected = guild.selected.as_ref();

        let mut rows = Vec::with_capacity(guild.rows.len().max(32));
        let mut active_live_ids = HashSet::new();
        let mut live_rows = std::mem::take(&mut self.live_rows);

        let push_channel = |channel: &Channel,
                            rows: &mut Vec<FlatRow>,
                            live_rows: &mut HashMap<SharedString, Entity<LiveVoiceMemberRow>>,
                            active_live_ids: &mut HashSet<SharedString>,
                            cx: &mut Context<Self>| {
            let is_selected = selected == Some(&channel.id);
            let name: SharedString = channel.name.clone().unwrap_or_default().into();
            let voice = channel.kind == ChannelKind::Voice;
            rows.push(FlatRow::Channel {
                id: channel.id.clone(),
                element_id: SharedString::from(channel.id.as_str().to_owned()),
                kind: channel.kind,
                name,
                bitrate: channel.bitrate,
                overwrites: channel.permission_overwrites.clone().into(),
                selected: is_selected,
            });
            if !voice {
                return;
            }
            let joined_call = call
                .as_ref()
                .map(|call| call.read(cx))
                .filter(|call| call.channel_id() == &channel.id);
            let members: Vec<VoiceMember> = {
                let voice = self.voice.read(cx);
                if let Some(call) = joined_call {
                    voice.in_call(call).into_owned()
                } else {
                    voice.in_channel(&channel.id).to_vec()
                }
            };
            let call_info = joined_call.map(|c| {
                let mut live_streams: HashSet<String> = match c.state() {
                    CallState::Live(live) => live
                        .streams()
                        .iter()
                        .map(|stream| stream.connection_id.clone())
                        .collect(),
                    CallState::Joining | CallState::Failed(_) => HashSet::new(),
                };
                if let Some(own_share) = c.live_share() {
                    live_streams.insert(own_share.to_owned());
                }
                (
                    c.connection_id().map(str::to_owned),
                    c.speaking_state().clone(),
                    live_streams,
                )
            });
            let Some((current_conn, speaking_state, live_streams)) = call_info else {
                for member in members {
                    rows.push(FlatRow::VoiceMember(member));
                }
                return;
            };
            for member in members {
                let current = current_conn.as_deref() == Some(member.connection_id.as_ref());
                let streaming =
                    member.streaming || live_streams.contains(member.connection_id.as_ref());
                let show_watch_stream = !current;
                active_live_ids.insert(member.connection_id.clone());
                let entity = if let Some(existing) = live_rows.get(&member.connection_id) {
                    let entity = existing.clone();
                    entity.update(cx, |row, cx| {
                        row.sync(member, streaming, show_watch_stream, cx)
                    });
                    entity
                } else {
                    let id = member.connection_id.clone();
                    let on_profile = on_profile.clone();
                    let entity = cx.new(|cx| {
                        LiveVoiceMemberRow::new(
                            member,
                            on_profile,
                            streaming,
                            show_watch_stream,
                            &speaking_state,
                            cx,
                        )
                    });
                    live_rows.insert(id, entity.clone());
                    entity
                };
                rows.push(FlatRow::LiveVoiceMember(entity));
            }
        };

        for channel in &tree.uncategorized {
            push_channel(channel, &mut rows, &mut live_rows, &mut active_live_ids, cx);
        }
        for (index, category) in tree.categories.iter().enumerate() {
            let collapsed = guild.collapsed.contains(&index);
            rows.push(FlatRow::Category {
                index,
                name: category.name.clone().into(),
                collapsed,
            });
            for channel in &category.channels {
                if !collapsed || selected == Some(&channel.id) {
                    push_channel(channel, &mut rows, &mut live_rows, &mut active_live_ids, cx);
                }
            }
        }

        live_rows.retain(|id, _| active_live_ids.contains(id));
        self.live_rows = live_rows;

        let old_len = guild.rows.len();
        let new_len = rows.len();
        let prefix = guild
            .rows
            .iter()
            .zip(&rows)
            .take_while(|(a, b)| a.same(b))
            .count();
        if prefix == old_len && old_len == new_len && guild.list_state.item_count() == new_len {
            return false;
        }
        let max_suffix = (old_len - prefix).min(new_len - prefix);
        let suffix = (0..max_suffix)
            .take_while(|&i| guild.rows[old_len - 1 - i].same(&rows[new_len - 1 - i]))
            .count();
        guild.rows = rows;
        if guild.list_state.item_count() == old_len {
            guild
                .list_state
                .splice(prefix..(old_len - suffix), new_len - prefix - suffix);
        } else {
            let count = guild.list_state.item_count();
            guild.list_state.splice(0..count, new_len);
        }
        true
    }

    fn render_flat_row(
        &self,
        index: usize,
        view: &WeakEntity<Self>,
        on_profile: &ProfileHandler,
        glide: &Glide,
    ) -> AnyElement {
        let Some(row) = self.guild.as_ref().and_then(|g| g.rows.get(index)) else {
            return div().into_any_element();
        };
        match row {
            FlatRow::Category {
                index,
                name,
                collapsed,
            } => {
                let category_index = *index;
                let view = view.clone();
                CategoryHeader::new(
                    ("category", category_index),
                    name.clone(),
                    *collapsed,
                    move |_, _, cx| {
                        view.update(cx, |this, cx| this.toggle_category(category_index, cx))
                            .ok();
                    },
                )
                .into_any_element()
            }
            FlatRow::Channel {
                id,
                element_id,
                kind,
                name,
                bitrate,
                overwrites,
                selected,
            } => {
                let row = ChannelRow::new(element_id.clone(), *kind, name.clone())
                    .selected(selected.then(|| glide.clone()));
                let opens = matches!(
                    kind,
                    ChannelKind::Text | ChannelKind::Announcement | ChannelKind::Voice
                );
                // A selected voice channel still joins: after leaving its
                // call it stays open, ready to join again.
                if !opens || (*selected && *kind != ChannelKind::Voice) {
                    return row.into_any_element();
                }
                let selection = ChannelSelected {
                    id: id.clone(),
                    kind: *kind,
                    name: name.clone(),
                    bitrate: *bitrate,
                    overwrites: overwrites.clone(),
                };
                let (clicked, pointed, at) = (view.clone(), view.clone(), id.clone());
                let row = row.on_click(move |_, _, cx| {
                    let selection = selection.clone();
                    clicked
                        .update(cx, |this, cx| this.select(selection, cx))
                        .ok();
                });
                if *kind == ChannelKind::Voice {
                    return row.into_any_element();
                }
                row.on_hover(move |entered, _, cx| {
                    let pointing = Pointing {
                        at: at.clone(),
                        entered: *entered,
                    };
                    pointed.update(cx, |_, cx| cx.emit(pointing)).ok();
                })
                .into_any_element()
            }
            // A block wrapper carries the spacing, as `ChannelRow` explains.
            FlatRow::LiveVoiceMember(row) => div()
                .pt(px(2.))
                .px(px(6.))
                .child(row.clone())
                .into_any_element(),
            FlatRow::VoiceMember(member) => div()
                .pt(px(2.))
                .px(px(6.))
                .child(VoiceMemberRow::from_member(
                    member.clone(),
                    on_profile.clone(),
                ))
                .into_any_element(),
        }
    }

    fn render_body(&self, guild: &GuildView, glide: &Glide, cx: &mut Context<Self>) -> AnyElement {
        match &guild.channels {
            Loadable::Loading => div()
                .flex()
                .justify_center()
                .py_4()
                .child(Spinner::new())
                .into_any_element(),
            Loadable::Failed(error) => div()
                .px_4()
                .text_sm()
                .text_color(Tokens::get(cx).danger)
                .child(error.clone())
                .into_any_element(),
            Loadable::Loaded(_) => {
                let view = cx.entity();
                let weak = cx.weak_entity();
                let on_profile = emit_from(weak.clone());
                let glide = glide.clone();
                let rows = list(guild.list_state.clone(), move |index, window, cx| {
                    let this = view.read(cx);
                    let row = this.render_flat_row(index, &weak, &on_profile, &glide);
                    let Some(guild) = &this.guild else {
                        return row;
                    };
                    let Some(shown) = guild
                        .fold
                        .as_ref()
                        .and_then(|fold| fold.shown(&guild.rows, index, window, cx))
                    else {
                        return row;
                    };
                    // Folding rows grow or shrink in place as they fade.
                    div()
                        .h(px(guild.rows[index].height() * shown))
                        .overflow_hidden()
                        .opacity(shown)
                        .child(row)
                        .into_any_element()
                })
                .size_full()
                .py_2();
                SmoothScroll::new(
                    SharedString::from(format!("channels-smooth-{}", guild.id.as_str())),
                    &guild.list_state,
                    rows,
                )
                .into_any_element()
            }
        }
    }
}

impl Render for ChannelList {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        #[cfg(test)]
        if let Some(counter) = &self.render_count {
            counter.fetch_add(1, Ordering::Relaxed);
        }
        self.drive_fold(window, cx);
        let Some(guild) = &self.guild else {
            return div()
                .size_full()
                .when(self.home, |list| list.child(self.render_home(cx)));
        };
        // Another server's channels fade in over the last one's.
        let shown = motion::presence(
            SharedString::from(format!("channels-shown-{}", guild.id.as_str())),
            true,
            motion::QUICK,
            window,
            cx,
        )
        .unwrap_or(1.);
        let glide = self.glide.clone().scrolled_by(&guild.list_state);
        let body = self.render_body(guild, &glide, cx);
        // Keyed by guild, so the capsule appears on another server's channel
        // rather than gliding across from this one's.
        let channels = glide.track(
            div().flex_1().min_h_0(),
            SharedString::from(format!("channels-glide-{}", guild.id.as_str())),
            &guild.selected,
            Tokens::get(cx).radius(Radius::Control),
            cx,
            [body],
        );
        let mut header =
            GuildHeader::new(guild.name.clone(), guild.banner.clone()).folded(guild.banner_folded);
        if self.emoji_settings {
            let view = cx.weak_entity();
            header = header.emoji_settings(guild.id.as_str().to_owned().into(), move |_, cx| {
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
mod bench {
    use std::collections::HashSet;
    use std::hint::black_box;
    use std::sync::Arc;
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::time::Instant;

    use gpui_kit::{AppContext as _, HeadlessAppContext, ListAlignment, ListState, px, size};
    use serde_json::json;

    use super::{ChannelList, GuildView};
    use crate::api::{Channel, ChannelId, ChannelTree, GuildId, Media, VoiceState};
    use crate::components::loadable::Loadable;
    use crate::components::voice_members::VoiceMembers;
    use crate::voice::SpeakingState;

    fn guild_id(id: &str) -> GuildId {
        serde_json::from_value(json!(id)).unwrap()
    }

    fn channel_id(id: &str) -> ChannelId {
        serde_json::from_value(json!(id)).unwrap()
    }

    fn make_tree(num_categories: usize, channels_per_cat: usize) -> (ChannelTree, Vec<ChannelId>) {
        let mut raw = Vec::with_capacity(num_categories * (channels_per_cat + 1));
        let mut voice_ids = Vec::new();
        let mut ch_idx = 0usize;
        for c in 0..num_categories {
            let cat_id = format!("cat_{c}");
            raw.push(
                serde_json::from_value::<Channel>(json!({
                    "id": cat_id,
                    "type": 4,
                    "name": format!("Category {c}"),
                    "position": c as i32,
                }))
                .unwrap(),
            );
            for j in 0..channels_per_cat {
                let id_str = format!("ch_{ch_idx}");
                let is_voice = j % 10 == 9;
                if is_voice {
                    voice_ids.push(channel_id(&id_str));
                }
                let name = if ch_idx.is_multiple_of(3) {
                    format!("🔥-channel-{ch_idx}")
                } else {
                    format!("general-discussion-{ch_idx}")
                };
                raw.push(
                    serde_json::from_value::<Channel>(json!({
                        "id": id_str,
                        "type": if is_voice { 2 } else { 0 },
                        "name": name,
                        "parent_id": cat_id,
                        "position": j as i32,
                        "bitrate": if is_voice { Some(64_000) } else { None },
                    }))
                    .unwrap(),
                );
                ch_idx += 1;
            }
        }
        (ChannelTree::new(raw), voice_ids)
    }

    fn make_voice_state(guild: &str, channel: Option<&str>, conn: &str, name: &str) -> VoiceState {
        serde_json::from_value(json!({
            "guild_id": guild,
            "channel_id": channel,
            "connection_id": conn,
            "self_mute": false,
            "self_deaf": false,
            "mute": false,
            "deaf": false,
            "member": {
                "user": {
                    "id": format!("u_{conn}"),
                    "username": name,
                }
            }
        }))
        .unwrap()
    }

    #[core::prelude::v1::test]
    #[ignore]
    fn channel_list_benchmark() {
        let mut cx = HeadlessAppContext::with_platform(
            gpui_kit::platform::current_platform(true).text_system(),
            Arc::new(gpui_kit::assets::AllAssets),
            gpui_kit::platform::current_headless_renderer,
        );
        cx.update(|cx| {
            gpui_kit::component::init(cx);
            crate::settings::AppSettings::init(cx);
            crate::fonts::init(cx);
            crate::emoji::init(cx);
        });

        let (tree, voice_ids) = make_tree(10, 30); // 300 channels, 30 voice channels
        let media = Media::new("https://media.example.test");

        // Populate 500 voice connections across 10 guilds (50 in viewed guild g0, 450 in g1..g9).
        let voice = cx.new(|_| VoiceMembers::default());
        voice.update(&mut cx, |vm, cx| {
            let mut g0_states = Vec::new();
            for i in 0..50usize {
                let ch = &voice_ids[i % voice_ids.len()];
                g0_states.push(make_voice_state(
                    "g0",
                    Some(ch.as_str()),
                    &format!("c_g0_{i}"),
                    &format!("Speaker {i:02}"),
                ));
            }
            vm.replace_guild(&guild_id("g0"), g0_states, &media, cx);
            for g in 1..10usize {
                let mut states = Vec::new();
                for i in 0..50usize {
                    states.push(make_voice_state(
                        &format!("g{g}"),
                        Some(&format!("other_vc_{g}_{}", i % 5)),
                        &format!("c_g{g}_{i}"),
                        &format!("OtherUser {g}-{i}"),
                    ));
                }
                vm.replace_guild(&guild_id(&format!("g{g}")), states, &media, cx);
            }
        });

        // 1. Measure 30 voice channel lookups across 500 connections (x1000 iterations).
        let lookup_start = Instant::now();
        let mut total_members = 0usize;
        voice.read_with(&cx, |vm, _| {
            for _ in 0..1000 {
                for ch in &voice_ids {
                    total_members += black_box(vm.in_channel(ch)).len();
                }
            }
        });
        black_box(total_members);
        let in_channel_30_us = lookup_start.elapsed().as_secs_f64() * 1e6 / 1000.0;

        // 2. Mount ChannelList in a real 240x800 headless window (offscreen WGPU + CosmicText).
        let renders = Arc::new(AtomicUsize::new(0));
        let renders_view = renders.clone();
        let voice_clone = voice.clone();
        let speaking = cx.new(|_| SpeakingState::default());
        let speaking_for_row = speaking.clone();
        let first_member = voice.read_with(&cx, |vm, _| vm.in_channel(&voice_ids[0])[0].clone());
        let list_entity = std::rc::Rc::new(std::cell::RefCell::new(None));
        let list_slot = list_entity.clone();
        let window_handle: gpui_kit::AnyWindowHandle = cx
            .open_window(size(px(240.), px(800.)), move |window, cx| {
                let entity = cx.new(|cx| {
                    let mut list =
                        ChannelList::new(voice_clone, Media::new("https://media.example.test"), cx);
                    list.render_count = Some(renders_view);
                    list.guild = Some(GuildView {
                        id: guild_id("g0"),
                        name: "Big Guild".into(),
                        banner: None,
                        channels: Loadable::Loaded(Arc::new(tree)),
                        selected: Some(channel_id("ch_0")),
                        restore: None,
                        collapsed: HashSet::new(),
                        rows: Vec::new(),
                        list_state: ListState::new(0, ListAlignment::Top, px(200.)),
                        banner_folded: false,
                        fold: None,
                        _load: None,
                    });
                    list.rebuild_rows(cx);
                    // Wire a live speaking row in near the top so speaking
                    // toggles genuinely repaint that leaf row.
                    let on_profile = super::emit_from(cx.weak_entity());
                    let row = cx.new(|cx| {
                        super::LiveVoiceMemberRow::new(
                            first_member,
                            on_profile,
                            false,
                            true,
                            &speaking_for_row,
                            cx,
                        )
                    });
                    if let Some(guild) = &mut list.guild {
                        guild.rows.insert(1, super::FlatRow::LiveVoiceMember(row));
                        let old_len = guild.list_state.item_count();
                        guild.list_state.splice(0..old_len, guild.rows.len());
                    }
                    list
                });
                *list_slot.borrow_mut() = Some(entity.clone());
                cx.new(|cx| gpui_kit::base::Root::new(entity, window, cx))
            })
            .expect("open headless window")
            .into();
        let list_view = list_entity.borrow().clone().unwrap();

        // Warmup frame 0 (builds caches / layout).
        let _ = cx.update_window(window_handle, |_, window, cx| window.draw(cx));

        // 3. Measure full ChannelList render (switching selected channel 20 times).
        let render_start = Instant::now();
        for i in 0..20usize {
            let target = channel_id(&format!("ch_{}", (i % 5) + 1));
            list_view.update(&mut cx, |list, cx| {
                if let Some(guild) = &mut list.guild {
                    guild.selected = Some(target);
                    for row in &mut guild.rows {
                        if let super::FlatRow::Channel { id, selected, .. } = row {
                            *selected = guild.selected.as_ref() == Some(id);
                        }
                    }
                }
                cx.notify();
            });
            let _ = cx.update_window(window_handle, |_, window, cx| window.draw(cx));
        }
        let render_300ch_ms = render_start.elapsed().as_secs_f64() * 1e3 / 20.0;

        // 4. Measure 60 cross-guild VoiceState updates (guild g5 while viewing g0).
        renders.store(0, Ordering::Relaxed);
        let cross_start = Instant::now();
        for i in 0..60usize {
            let st = make_voice_state(
                "g5",
                Some(&format!("other_vc_5_{}", i % 5)),
                &format!("c_g5_churn_{}", i % 10),
                "ChurnUser",
            );
            voice.update(&mut cx, |vm, cx| vm.apply(st, &media, cx));
            let _ = cx.update_window(window_handle, |_, window, cx| window.draw(cx));
        }
        let cross_guild_60_ms = cross_start.elapsed().as_secs_f64() * 1e3;
        let cross_guild_renders = renders.load(Ordering::Relaxed);

        // 5. Measure 60 SpeakingState toggles while viewing g0.
        renders.store(0, Ordering::Relaxed);
        let speak_start = Instant::now();
        for i in 0..60usize {
            let mut active = HashSet::new();
            if i.is_multiple_of(2) {
                active.insert("c_g0_0".to_owned());
            }
            speaking.update(&mut cx, |s, cx| s.set(active, cx));
            let _ = cx.update_window(window_handle, |_, window, cx| window.draw(cx));
        }
        let speaking_60_ms = speak_start.elapsed().as_secs_f64() * 1e3;
        let speaking_renders = renders.load(Ordering::Relaxed);

        println!(
            "BENCH {{\"in_channel_30_us\":{:.3},\"render_300ch_ms\":{:.3},\"cross_guild_60_ms\":{:.3},\"cross_guild_renders\":{},\"speaking_60_ms\":{:.3},\"speaking_renders\":{}}}",
            in_channel_30_us,
            render_300ch_ms,
            cross_guild_60_ms,
            cross_guild_renders,
            speaking_60_ms,
            speaking_renders,
        );
    }
}
