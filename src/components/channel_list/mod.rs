mod category_header;
mod channel_icon;
mod channel_row;
mod guild_header;
mod voice_member_row;

use std::collections::{HashMap, HashSet};
#[cfg(test)]
use std::sync::Arc;
#[cfg(test)]
use std::sync::atomic::{AtomicUsize, Ordering};

use gpui_kit::assets::IconName;
use gpui_kit::component::{ActiveTheme as _, Icon, StyledExt as _, h_flex, spinner::Spinner};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use crate::api::{Channel, ChannelId, ChannelKind, ChannelTree, GuildId, Session};
use crate::components::chat::Author;
use crate::components::context_menu::UserMenu;
use crate::components::guild_rail::GuildSelected;
use crate::components::loadable::Loadable;
use crate::components::profile_trigger::{ProfileRequested, emit_from};
use crate::components::user_panel::UserPanel;
use crate::components::voice_members::{VoiceMember, VoiceMembers, VoiceMembersChanged};
use crate::runtime::spawn_request;
use crate::voice::VoiceCall;
use category_header::CategoryHeader;
use channel_row::ChannelRow;
use guild_header::GuildHeader;
use voice_member_row::{LiveVoiceMemberRow, VoiceMemberRow};

pub struct ChannelList {
    session: Session,
    me: Author,
    user_menu: UserMenu,
    guild: Option<GuildView>,
    home: bool,
    voice: Entity<VoiceMembers>,
    call: Option<(Entity<VoiceCall>, Subscription)>,
    /// Isolated leaf views for members in our currently joined voice channel so
    /// 5–20 Hz speaking updates never re-render `ChannelList`.
    live_rows: HashMap<SharedString, Entity<LiveVoiceMemberRow>>,
    _voice_subscribed: Subscription,
    #[cfg(test)]
    render_count: Option<Arc<AtomicUsize>>,
}

struct GuildView {
    id: GuildId,
    name: SharedString,
    banner: Option<SharedString>,
    channels: Loadable<ChannelTree>,
    selected: Option<ChannelId>,
    collapsed: HashSet<usize>,
    /// Cached flattened visible rows rendered lazily via `list(list_state)`.
    rows: Vec<FlatRow>,
    list_state: ListState,
    _load: Task<()>,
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
        selected: bool,
    },
    VoiceMember {
        member: VoiceMember,
        first_in_channel: bool,
        /// `Some` when this member is in our active call; observes
        /// `SpeakingState` directly without dirtying `ChannelList`.
        live: Option<Entity<LiveVoiceMemberRow>>,
    },
}

#[derive(Clone)]
pub struct ChannelSelected {
    pub id: ChannelId,
    pub kind: ChannelKind,
    pub name: SharedString,
    pub bitrate: Option<i64>,
}

impl EventEmitter<ChannelSelected> for ChannelList {}

pub(super) struct SettingsRequested;

impl EventEmitter<SettingsRequested> for ChannelList {}

pub(super) struct FriendsSelected;

impl EventEmitter<FriendsSelected> for ChannelList {}

impl EventEmitter<ProfileRequested> for ChannelList {}

impl ChannelList {
    pub(super) fn new(
        session: Session,
        me: Author,
        voice: Entity<VoiceMembers>,
        user_menu: UserMenu,
        cx: &mut Context<Self>,
    ) -> Self {
        let voice_subscribed = cx.subscribe(&voice, |this, _, event: &VoiceMembersChanged, cx| {
            if this
                .guild
                .as_ref()
                .is_some_and(|guild| event.affects_guild(&guild.id))
            {
                this.rebuild_rows(cx);
                cx.notify();
            }
        });
        Self {
            session,
            me,
            user_menu,
            guild: None,
            home: false,
            _voice_subscribed: voice_subscribed,
            voice,
            call: None,
            live_rows: HashMap::new(),
            #[cfg(test)]
            render_count: None,
        }
    }

    pub fn set_call(&mut self, call: Option<Entity<VoiceCall>>, cx: &mut Context<Self>) {
        self.live_rows.clear();
        self.call = call.map(|call| {
            let observed = cx.observe(&call, |this, _, cx| {
                this.rebuild_rows(cx);
                cx.notify();
            });
            (call, observed)
        });
        self.rebuild_rows(cx);
        cx.notify();
    }

    pub fn show_guild(&mut self, guild: &GuildSelected, window: &Window, cx: &mut Context<Self>) {
        self.home = false;
        let (session, id) = (self.session.clone(), guild.id.clone());
        let load = spawn_request(
            window,
            cx,
            async move { session.channels(&id).await },
            |this, result, _, cx| {
                if let Some(guild) = &mut this.guild {
                    guild.channels = result.into();
                    this.rebuild_rows(cx);
                    cx.notify();
                }
            },
        );
        self.live_rows.clear();
        self.guild = Some(GuildView {
            id: guild.id.clone(),
            name: guild.name.clone(),
            banner: guild.banner.clone(),
            channels: Loadable::Loading,
            selected: None,
            collapsed: HashSet::new(),
            rows: Vec::new(),
            list_state: ListState::new(0, ListAlignment::Top, px(200.)),
            _load: load,
        });
        cx.notify();
    }

    pub(super) fn show_home(&mut self, cx: &mut Context<Self>) {
        self.guild = None;
        self.home = true;
        cx.notify();
    }

    fn home_sidebar(&self, cx: &Context<Self>) -> impl IntoElement {
        let theme = cx.theme();
        div()
            .px_2()
            .py_2()
            .child(
                h_flex()
                    .id("friends")
                    .h_9()
                    .px_2()
                    .gap_2()
                    .rounded_md()
                    .bg(theme.sidebar_accent)
                    .text_color(theme.sidebar_foreground)
                    .text_sm()
                    .font_semibold()
                    .cursor_pointer()
                    .child(Icon::new(IconName::Users))
                    .child("Friends")
                    .on_click(cx.listener(|_, _, _, cx| cx.emit(FriendsSelected))),
            )
            .child(
                div()
                    .mt_3()
                    .px_2()
                    .py_2()
                    .text_sm()
                    .font_semibold()
                    .text_color(theme.muted_foreground)
                    .child("Direct Messages"),
            )
    }

    fn select(&mut self, channel: ChannelSelected, cx: &mut Context<Self>) {
        let Some(guild) = &mut self.guild else {
            return;
        };
        if guild.selected.as_ref() == Some(&channel.id) {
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

    fn toggle_category(&mut self, index: usize, cx: &mut Context<Self>) {
        if let Some(guild) = &mut self.guild {
            if !guild.collapsed.remove(&index) {
                guild.collapsed.insert(index);
            }
            self.rebuild_rows(cx);
            cx.notify();
        }
    }

    fn rebuild_rows(&mut self, cx: &mut Context<Self>) {
        let Some(guild) = &mut self.guild else {
            self.live_rows.clear();
            return;
        };
        let Loadable::Loaded(tree) = &guild.channels else {
            let old_len = guild.list_state.item_count();
            guild.rows.clear();
            if old_len > 0 {
                guild.list_state.splice(0..old_len, 0);
            }
            self.live_rows.clear();
            return;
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
            rows.push(FlatRow::Channel {
                id: channel.id.clone(),
                element_id: SharedString::from(channel.id.as_str().to_owned()),
                kind: channel.kind,
                name,
                bitrate: channel.bitrate,
                selected: is_selected,
            });
            if channel.kind != ChannelKind::Voice {
                return;
            }
            let joined_call = call
                .as_ref()
                .map(|call| call.read(cx))
                .filter(|call| call.channel_id() == &channel.id);
            let voice = self.voice.read(cx);
            let members: Vec<VoiceMember> = if let Some(call) = joined_call {
                voice.in_call(call).into_owned()
            } else {
                voice.in_channel(&channel.id).to_vec()
            };
            let call_info = joined_call.map(|call| {
                (
                    call.connection_id().map(str::to_owned),
                    call.speaking_state().clone(),
                )
            });
            for (idx, member) in members.into_iter().enumerate() {
                let live = if let Some((current_conn, speaking_state)) = &call_info {
                    let current = current_conn.as_deref() == Some(member.connection_id.as_ref());
                    let show_watch_stream = !current;
                    active_live_ids.insert(member.connection_id.clone());
                    let entity = if let Some(existing) = live_rows.get(&member.connection_id) {
                        let entity = existing.clone();
                        let m = member.clone();
                        entity.update(cx, |row, cx| row.sync(m, current, show_watch_stream, cx));
                        entity
                    } else {
                        let m = member.clone();
                        let on_profile = on_profile.clone();
                        let entity = cx.new(|cx| {
                            LiveVoiceMemberRow::new(
                                m,
                                on_profile,
                                self.user_menu.clone(),
                                current,
                                show_watch_stream,
                                speaking_state,
                                cx,
                            )
                        });
                        live_rows.insert(member.connection_id.clone(), entity.clone());
                        entity
                    };
                    Some(entity)
                } else {
                    None
                };
                rows.push(FlatRow::VoiceMember {
                    member,
                    first_in_channel: idx == 0,
                    live,
                });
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

        let new_len = rows.len();
        let old_len = guild.list_state.item_count();
        guild.rows = rows;
        guild.list_state.splice(0..old_len, new_len);
    }

    fn render_flat_row(&self, index: usize, view: &WeakEntity<Self>) -> AnyElement {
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
                selected,
            } => {
                let row =
                    ChannelRow::new(element_id.clone(), *kind, name.clone()).selected(*selected);
                let opens = matches!(
                    kind,
                    ChannelKind::Text | ChannelKind::Announcement | ChannelKind::Voice
                );
                if !opens || *selected {
                    return row.into_any_element();
                }
                let selection = ChannelSelected {
                    id: id.clone(),
                    kind: *kind,
                    name: name.clone(),
                    bitrate: *bitrate,
                };
                let view = view.clone();
                row.on_click(move |_, _, cx| {
                    let selection = selection.clone();
                    view.update(cx, |this, cx| this.select(selection, cx)).ok();
                })
                .into_any_element()
            }
            FlatRow::VoiceMember {
                member,
                first_in_channel,
                live,
            } => {
                let wrapper = div()
                    .ml_6()
                    .mr_2()
                    .when(*first_in_channel, |d| d.pt_1())
                    .when(!*first_in_channel, |d| d.pt(px(2.)));
                match live {
                    Some(entity) => wrapper.child(entity.clone()).into_any_element(),
                    None => {
                        let on_profile = emit_from(view.clone());
                        wrapper
                            .child(
                                VoiceMemberRow::new(
                                    member.connection_id.clone(),
                                    member.author.clone(),
                                    on_profile,
                                    self.user_menu.clone(),
                                )
                                .muted(member.muted, member.deafened),
                            )
                            .into_any_element()
                    }
                }
            }
        }
    }

    fn render_body(&self, guild: &GuildView, cx: &mut Context<Self>) -> AnyElement {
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
                .text_color(cx.theme().danger)
                .child(error.clone())
                .into_any_element(),
            Loadable::Loaded(_) => {
                let view = cx.entity();
                let weak = cx.weak_entity();
                list(guild.list_state.clone(), move |index, _, cx| {
                    view.read(cx).render_flat_row(index, &weak)
                })
                .size_full()
                .py_2()
                .into_any_element()
            }
        }
    }
}

impl Render for ChannelList {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        #[cfg(test)]
        if let Some(counter) = &self.render_count {
            counter.fetch_add(1, Ordering::Relaxed);
        }
        let (header, body) = match &self.guild {
            Some(guild) => (
                Some(GuildHeader::new(guild.name.clone(), guild.banner.clone())),
                Some(self.render_body(guild, cx)),
            ),
            None if self.home => (None, Some(self.home_sidebar(cx).into_any_element())),
            None => (None, None),
        };
        div()
            .w(px(240.))
            .h_full()
            .flex_none()
            .flex()
            .flex_col()
            .bg(cx.theme().sidebar)
            .border_l_1()
            .border_r_1()
            .border_color(cx.theme().sidebar_border)
            .children(header)
            .child(div().id("channels").flex_1().min_h_0().children(body))
            .child(UserPanel::new(
                self.me.clone(),
                self.call.as_ref().map(|(call, _)| call.clone()),
                self.user_menu.clone(),
                cx.listener(|_, _, _, cx| cx.emit(SettingsRequested)),
            ))
    }
}

#[cfg(test)]
mod bench {
    use std::collections::HashSet;
    use std::hint::black_box;
    use std::sync::Arc;
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::time::Instant;

    use gpui_kit::{AppContext as _, HeadlessAppContext, ListAlignment, ListState, Task, px, size};
    use serde_json::json;

    use super::{ChannelList, GuildView};
    use crate::api::{
        Channel, ChannelId, ChannelTree, GuildId, Media, Session, UserId, VoiceState,
    };
    use crate::components::chat::Author;
    use crate::components::loadable::Loadable;
    use crate::components::voice_members::VoiceMembers;
    use crate::voice::SpeakingState;

    fn guild_id(id: &str) -> GuildId {
        serde_json::from_value(json!(id)).unwrap()
    }

    fn channel_id(id: &str) -> ChannelId {
        serde_json::from_value(json!(id)).unwrap()
    }

    fn user_id(id: &str) -> UserId {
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
            crate::fonts::init(cx);
            crate::emoji::init(cx);
        });

        let (tree, voice_ids) = make_tree(10, 30); // 300 channels, 30 voice channels
        let media = Media::new("https://media.example.test");
        let me = Author {
            id: user_id("me"),
            name: "BenchmarkUser".into(),
            avatar: None,
        };
        let session = Session::for_test();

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
        let list_entity = std::rc::Rc::new(std::cell::RefCell::new(None));
        let list_slot = list_entity.clone();
        let (window_handle, _) = cx
            .update(|cx| {
                gpui_kit::open_window(
                    gpui_kit::WindowOptions {
                        window_bounds: Some(gpui_kit::WindowBounds::Windowed(gpui_kit::Bounds {
                            origin: gpui_kit::Point::default(),
                            size: size(px(240.), px(800.)),
                        })),
                        focus: false,
                        show: false,
                        ..Default::default()
                    },
                    cx,
                    move |window, cx| {
                        let friends = cx.new(|cx| {
                            crate::components::friends::FriendsView::new(
                                session.clone(),
                                window,
                                cx,
                            )
                        });
                        let user_menu = super::UserMenu::new(me.id.clone(), friends.downgrade());
                        let entity = cx.new(|cx| {
                            let mut list =
                                ChannelList::new(session, me, voice_clone, user_menu.clone(), cx);
                            list.render_count = Some(renders_view);
                            list.guild = Some(GuildView {
                                id: guild_id("g0"),
                                name: "Big Guild".into(),
                                banner: None,
                                channels: Loadable::Loaded(tree),
                                selected: Some(channel_id("ch_0")),
                                collapsed: HashSet::new(),
                                rows: Vec::new(),
                                list_state: ListState::new(0, ListAlignment::Top, px(200.)),
                                _load: Task::ready(()),
                            });
                            list.rebuild_rows(cx);
                            // Wire a live speaking row into the first voice member slot so
                            // speaking toggles genuinely repaint that leaf row.
                            let on_profile = super::emit_from(cx.weak_entity());
                            if let Some(guild) = &mut list.guild {
                                for row in &mut guild.rows {
                                    if let super::FlatRow::VoiceMember { member, live, .. } = row {
                                        let m = member.clone();
                                        let sp = speaking_for_row.clone();
                                        let op = on_profile.clone();
                                        *live = Some(cx.new(|cx| {
                                            super::LiveVoiceMemberRow::new(
                                                m,
                                                op,
                                                user_menu.clone(),
                                                false,
                                                true,
                                                &sp,
                                                cx,
                                            )
                                        }));
                                        break;
                                    }
                                }
                            }
                            list
                        });
                        *list_slot.borrow_mut() = Some(entity.clone());
                        entity
                    },
                )
            })
            .expect("open headless window");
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
