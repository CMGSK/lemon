use std::collections::{HashMap, HashSet};
use std::rc::Rc;

use gpui_kit::assets::IconName;
use gpui_kit::component::v_flex;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use crate::call::controls;
use crate::call::member_card::{CardStream, LiveVoiceMemberCard};
use crate::call::members::{VoiceMembers, VoiceMembersChanged};
use crate::call::mute_button::MuteButton;
use crate::call::tile_grid::TileGrid;
use crate::call::{CallState, StreamStatsState, VoiceCall, Watching};
use crate::context_menu::stream_menu;
use crate::stream::stats;
use crate::stream::video::StreamVideo;
use crate::stream::volume::StreamVolume;
use lemon_components::button::IconButton;
use lemon_components::feedback::{Loading, Note};
use lemon_components::pane::PaneHeader;
use lemon_components::window::WindowFocus;

pub struct VoiceView {
    call: Entity<VoiceCall>,
    voice: Entity<VoiceMembers>,
    stream_volume: Entity<StreamVolume>,
    show_stats: bool,
    stats_overlay: Entity<StreamStatsOverlay>,
    video: Option<Entity<StreamVideo>>,
    focus: Entity<WindowFocus>,
    cards: HashMap<SharedString, Entity<LiveVoiceMemberCard>>,
    grid: TileGrid<Entity<LiveVoiceMemberCard>>,
    mute: Entity<MuteButton>,
    _subscriptions: [Subscription; 2],
}

impl VoiceView {
    pub fn new(
        call: Entity<VoiceCall>,
        voice: Entity<VoiceMembers>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let stream_stats = call.read(cx).stream_stats().clone();
        let focus = cx.new(|cx| WindowFocus::new(window, cx));
        let weak = cx.weak_entity();
        let stats_overlay = cx.new(|cx| {
            StreamStatsOverlay::new(
                stream_stats,
                Rc::new(move |_, _, cx| {
                    let _ = weak.update(cx, |this, cx| this.toggle_stats(cx));
                }),
                cx,
            )
        });
        let subscriptions = [
            cx.observe(&call, |this, _, cx| {
                this.sync_stats_streamer(cx);
                this.sync_cards(cx);
                cx.notify();
            }),
            cx.subscribe(&voice, |this, _, event: &VoiceMembersChanged, cx| {
                let channel = this.call.read(cx).channel_id();
                if !event.affects_channel(channel) {
                    return;
                }
                if this.show_stats {
                    this.sync_stats_streamer(cx);
                }
                let changed = this.sync_cards(cx);
                if changed && !this.is_watching(cx) {
                    cx.notify();
                }
            }),
        ];
        let talking = call.read(cx).muted_voice().clone();
        let mut this = Self {
            mute: cx.new(|cx| MuteButton::new(|button| button.tile().large(), Some(talking), cx)),
            stream_volume: cx.new(|cx| StreamVolume::new(call.clone(), window, cx)),
            call,
            voice,
            show_stats: false,
            stats_overlay,
            video: None,
            focus,
            cards: HashMap::new(),
            grid: TileGrid::default(),
            _subscriptions: subscriptions,
        };
        this.sync_cards(cx);
        this
    }

    fn sync_cards(&mut self, cx: &mut Context<Self>) -> bool {
        let (members, current_conn, live_share, streams, speaking, previews, self_view) = {
            let call = self.call.read(cx);
            let members = self.voice.read(cx).in_call(call).into_owned();
            let streams = match call.state() {
                CallState::Live(live) => live.streams().to_vec(),
                CallState::Joining | CallState::Failed(_) => Vec::new(),
            };
            (
                members,
                call.connection_id().map(str::to_owned),
                call.live_share().map(str::to_owned),
                streams,
                call.speaking_state().clone(),
                call.previews().clone(),
                call.self_view().clone(),
            )
        };
        let mut active = HashSet::with_capacity(members.len());
        let mut tiles = Vec::with_capacity(members.len());
        let mut structure_changed = false;
        for member in members {
            let connection_id = member.connection_id.clone();
            let current = current_conn.as_deref() == Some(connection_id.as_ref());
            let stream = if live_share.as_deref() == Some(connection_id.as_ref()) {
                CardStream::Ours
            } else if let Some(stream) = streams
                .iter()
                .find(|stream| *stream.connection_id == *connection_id)
            {
                CardStream::Theirs(stream.streamer.clone())
            } else {
                CardStream::None
            };
            active.insert(connection_id.clone());
            let card = if let Some(card) = self.cards.get(&connection_id) {
                card.update(cx, |card, cx| {
                    card.sync(member, !current, stream, &previews, cx);
                });
                card.clone()
            } else {
                let card = cx.new(|cx| {
                    LiveVoiceMemberCard::new(
                        member,
                        !current,
                        stream,
                        self.call.clone(),
                        &speaking,
                        &previews,
                        &self_view,
                        &self.focus,
                        cx,
                    )
                });
                self.cards.insert(connection_id.clone(), card.clone());
                structure_changed = true;
                card
            };
            tiles.push((connection_id, card));
        }
        let before = self.cards.len();
        self.cards.retain(|id, _| active.contains(id));
        self.grid.set(tiles, cx);
        structure_changed || self.cards.len() != before
    }

    fn is_watching(&self, cx: &App) -> bool {
        matches!(
            self.call.read(cx).state(),
            CallState::Live(live) if live.watching().is_some()
        )
    }

    fn toggle_stats(&mut self, cx: &mut Context<Self>) {
        self.show_stats = !self.show_stats;
        let show = self.show_stats;
        self.stats_overlay
            .update(cx, |overlay, cx| overlay.set_show_panel(show, cx));
        self.sync_stats_streamer(cx);
        cx.notify();
    }

    pub(crate) fn take_video(&mut self) -> Option<Entity<StreamVideo>> {
        self.video.take()
    }

    pub(crate) fn give_video(
        &mut self,
        video: Option<Entity<StreamVideo>>,
        cx: &mut Context<Self>,
    ) {
        if let Some(video) = video {
            self.video = Some(video);
            cx.notify();
        }
    }

    fn member_name(&self, connection_id: &str, cx: &App) -> Option<SharedString> {
        let channel = self.call.read(cx).channel_id();
        self.voice.read(cx).member_name(channel, connection_id)
    }

    fn sync_stats_streamer(&self, cx: &mut Context<Self>) {
        if !self.show_stats {
            return;
        }
        let streamer = match self.call.read(cx).state() {
            CallState::Live(live) => live.watching().and_then(|watching| {
                live.streams()
                    .iter()
                    .find(|stream| stream.streamer == watching.streamer)
                    .and_then(|stream| self.member_name(&stream.connection_id, cx))
            }),
            _ => None,
        }
        .unwrap_or_default();
        self.stats_overlay
            .update(cx, |overlay, cx| overlay.set_streamer(streamer, cx));
    }

    fn render_members(&mut self, window: &Window, cx: &Context<Self>) -> AnyElement {
        let grid = self.grid.render(window, cx);
        div().size_full().p_4().child(grid).into_any_element()
    }

    fn render_watching(
        &self,
        watching: &Watching,
        video: &Entity<StreamVideo>,
        _cx: &Context<Self>,
    ) -> AnyElement {
        let menu_trigger = deferred(stream_menu(
            div()
                .id(("watched-stream", video.entity_id()))
                .absolute()
                .inset_0(),
            &self.call,
            &watching.streamer,
        ));
        let screen = div()
            .relative()
            .size_full()
            .flex()
            .items_center()
            .justify_center()
            .child(video.clone())
            .child(menu_trigger)
            .child(self.stats_overlay.clone());
        div().size_full().p_4().child(screen).into_any_element()
    }
}

type ToggleStatsFn = Rc<dyn Fn(&ClickEvent, &mut Window, &mut App)>;

struct StreamStatsOverlay {
    stats: Entity<StreamStatsState>,
    history: stats::StatsHistory,
    scroll: ScrollHandle,
    streamer: SharedString,
    show_panel: bool,
    on_toggle: ToggleStatsFn,
    _stats: Subscription,
}

impl StreamStatsOverlay {
    fn new(
        stats: Entity<StreamStatsState>,
        on_toggle: ToggleStatsFn,
        cx: &mut Context<Self>,
    ) -> Self {
        let mut history = stats::StatsHistory::default();
        history.record(stats.read(cx).get());
        let subscription = cx.observe(&stats, |this, stats, cx| {
            this.history.record(stats.read(cx).get());
            cx.notify();
        });
        Self {
            stats,
            history,
            scroll: ScrollHandle::new(),
            streamer: SharedString::default(),
            show_panel: false,
            on_toggle,
            _stats: subscription,
        }
    }

    fn set_show_panel(&mut self, show: bool, cx: &mut Context<Self>) {
        if self.show_panel != show {
            self.show_panel = show;
            cx.notify();
        }
    }

    fn set_streamer(&mut self, streamer: SharedString, cx: &mut Context<Self>) {
        if self.streamer != streamer {
            self.streamer = streamer;
            cx.notify();
        }
    }
}

impl Render for StreamStatsOverlay {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let stats = self.stats.read(cx).get();
        let on_badge = self.on_toggle.clone();
        let on_close = self.on_toggle.clone();
        let panel = self.show_panel.then(|| {
            deferred(
                div()
                    .absolute()
                    .top_2()
                    .right_2()
                    .bottom_2()
                    .child(stats::panel(
                        stats,
                        &self.history,
                        self.streamer.as_ref(),
                        &self.scroll,
                        move |event, window, cx| on_close(event, window, cx),
                        cx,
                    )),
            )
        });
        div()
            .absolute()
            .inset_0()
            .child(deferred(div().absolute().top_2().left_2().child(
                stats::badge(
                    stats.and_then(|s| s.video.as_ref()),
                    self.show_panel,
                    move |event, window, cx| on_badge(event, window, cx),
                    cx,
                ),
            )))
            .children(panel)
    }
}

impl Render for VoiceView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let streamer = match self.call.read(cx).state() {
            CallState::Live(live) => live.watching().map(|watching| watching.streamer.clone()),
            _ => None,
        };
        let current = self.video.as_ref().map(|video| video.read(cx).streamer());
        if streamer.as_ref() != current {
            self.video = streamer.map(|streamer| {
                cx.new(|cx| StreamVideo::new(self.call.clone(), streamer, window, cx))
            });
        }
        let watching = self.is_watching(cx);
        let call = self.call.read(cx);
        let stats_toggle = IconButton::new(
            "stats-for-nerds-toggle",
            IconName::ChartColumn,
            if self.show_stats {
                "Hide stats for nerds"
            } else {
                "Stats for nerds"
            },
        )
        .active(self.show_stats)
        .on_click(cx.listener(|this, _, _, cx| this.toggle_stats(cx)));
        let header = PaneHeader::new(IconName::Volume2, call.name().clone())
            .when(watching, |header| header.tool(stats_toggle));

        let centered = |content: AnyElement| {
            v_flex()
                .size_full()
                .items_center()
                .justify_center()
                .gap_2()
                .child(content)
                .into_any_element()
        };
        let body = match call.state() {
            CallState::Joining => centered(Loading::new().label("Joining…").into_any_element()),
            CallState::Failed(error) => centered(Note::error(error.clone()).into_any_element()),
            CallState::Live(live) => match (live.watching(), &self.video) {
                (Some(watching), Some(video)) => self.render_watching(watching, video, cx),
                _ => self.render_members(window, cx),
            },
        };

        v_flex()
            .size_full()
            .min_w_0()
            .child(header)
            .child(div().flex_1().min_h_0().child(body))
            .child(controls::bar(
                &self.call,
                &self.mute,
                &self.stream_volume,
                cx,
            ))
    }
}
