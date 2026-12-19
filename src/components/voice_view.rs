use std::collections::{HashMap, HashSet};
use std::rc::Rc;

use gpui_kit::assets::IconName;
use gpui_kit::component::{h_flex, spinner::Spinner, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use crate::components::call_controls;
use crate::components::context_menu::stream_menu;
use crate::components::pane_header::{PaneHeader, tool_button};
use crate::components::stream_stats;
use crate::components::stream_video::StreamVideo;
use crate::components::stream_volume::StreamVolume;
use crate::components::voice_member_card::{self, CardStream, LiveVoiceMemberCard};
use crate::components::voice_members::{VoiceMembers, VoiceMembersChanged};
use crate::components::window_focus::WindowFocus;
use crate::design::surface::Tip as _;
use crate::design::tokens::Tokens;
use crate::voice::{CallState, LiveStream, StreamStatsState, VoiceCall, Watching};

const TILE_GAP: f32 = 12.;

/// How many columns of tiles, and how wide, fit `count` tiles in `area` at
/// their largest. Ties go to fewer columns.
fn tile_layout(count: usize, area: Size<Pixels>) -> (usize, f32) {
    let (width, height) = (f32::from(area.width), f32::from(area.height));
    let mut best = (1, 0.);
    for columns in 1..=count {
        let rows = count.div_ceil(columns);
        let by_width = (width - TILE_GAP * (columns - 1) as f32) / columns as f32;
        let by_height =
            (height - TILE_GAP * (rows - 1) as f32) / rows as f32 * voice_member_card::ASPECT_RATIO;
        let tile = by_width.min(by_height).max(0.);
        if tile > best.1 {
            best = (columns, tile);
        }
    }
    best
}

/// Shows a voice call: who is in it, who is sharing their screen, the stream
/// being watched, and the controls for our mic, sound, share and leaving.
pub struct VoiceView {
    call: Entity<VoiceCall>,
    voice: Entity<VoiceMembers>,
    stream_volume: Entity<StreamVolume>,
    /// Kept while switching streams.
    show_stats: bool,
    stats_overlay: Entity<StreamStatsOverlay>,
    video: Option<Entity<StreamVideo>>,
    /// Our tile pauses a moment after the window goes to the background.
    focus: Entity<WindowFocus>,
    /// Isolated leaf views for call tiles so speaking and preview updates only
    /// re-render the affected tile.
    cards: HashMap<SharedString, Entity<LiveVoiceMemberCard>>,
    _subscriptions: [Subscription; 3],
}

impl VoiceView {
    pub(super) fn new(
        call: Entity<VoiceCall>,
        voice: Entity<VoiceMembers>,
        user_menu: UserMenu,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let stream_stats = call.read(cx).stream_stats().clone();
        let talking = call.read(cx).muted_voice().clone();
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
            // The mute button glows while you talk muted.
            cx.observe(&talking, |_, _, cx| cx.notify()),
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
        let mut this = Self {
            stream_volume: cx.new(|cx| StreamVolume::new(call.clone(), window, cx)),
            call,
            voice,
            show_stats: false,
            stats_overlay,
            video: None,
            focus,
            cards: HashMap::new(),
            _subscriptions: subscriptions,
        };
        this.sync_cards(cx);
        this
    }

    /// Reconciles cached tile entities with current call members and streams.
    /// Returns `true` if tiles were added or removed (changing the grid layout).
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
            if let Some(card) = self.cards.get(&connection_id) {
                card.update(cx, |card, cx| {
                    card.sync(member, !current, stream, &previews, cx)
                });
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
                self.cards.insert(connection_id, card);
                structure_changed = true;
            }
        }
        let before = self.cards.len();
        self.cards.retain(|id, _| active.contains(id));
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

    /// Hands the live stream video off to another presenter (such as PiP) when
    /// the call pane moves out of sight.
    pub(crate) fn take_video(&mut self) -> Option<Entity<StreamVideo>> {
        self.video.take()
    }

    /// Receives a live stream video back (e.g. when returning from PiP),
    /// keeping the existing surface and subscription alive without a blink.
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

    /// A card for everyone in the call, as large as the pane allows, with a
    /// short last row centered.
    fn render_members(&self, _streams: &[LiveStream], cx: &Context<Self>) -> AnyElement {
        let call = self.call.read(cx);
        let members = self.voice.read(cx).in_call(call);
        let cards: Vec<_> = members
            .iter()
            .filter_map(|member| self.cards.get(&member.connection_id).cloned())
            .collect();
        let grid = container_query(move |area, _, _| {
            let (columns, width) = tile_layout(cards.len(), area);
            let mut cards = cards
                .into_iter()
                .map(|card| div().flex_none().w(px(width)).child(card));
            let rows = std::iter::from_fn(|| {
                let row: Vec<_> = cards.by_ref().take(columns).collect();
                (!row.is_empty()).then(|| h_flex().gap(px(TILE_GAP)).children(row))
            });
            v_flex()
                .size_full()
                .items_center()
                .justify_center()
                .gap(px(TILE_GAP))
                .children(rows)
        });
        div().size_full().p_4().child(grid).into_any_element()
    }

    /// The watched stream with its clickable decoder badge and optional stats
    /// for nerds HUD.
    fn render_watching(
        &self,
        watching: &Watching,
        video: &Entity<StreamVideo>,
        _cx: &Context<Self>,
    ) -> AnyElement {
        // Native video covers hitboxes in the base layer. Put the menu's
        // trigger above it without moving the video itself.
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

/// Isolated overlay view for the decoder badge and "Stats for nerds" panel.
/// Observes `Entity<StreamStatsState>` directly so 1 Hz stats updates never
/// re-render `VoiceView`, `StreamVideo`, or `ChannelList`.
struct StreamStatsOverlay {
    stats: Entity<StreamStatsState>,
    history: stream_stats::StatsHistory,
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
        let mut history = stream_stats::StatsHistory::default();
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
                    .child(stream_stats::panel(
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
                stream_stats::badge(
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
        let t = Tokens::get(cx);
        let watching = self.is_watching(cx);
        let call = self.call.read(cx);
        let muted = t.ink_muted;
        let stats_toggle = tool_button(
            "stats-for-nerds-toggle",
            IconName::ChartColumn,
            self.show_stats,
            cx,
        )
        .tip(if self.show_stats {
            "Hide stats for nerds"
        } else {
            "Stats for nerds"
        })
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
            CallState::Joining => centered(
                h_flex()
                    .gap_2()
                    .text_color(muted)
                    .child(Spinner::new())
                    .child("Joining…")
                    .into_any_element(),
            ),
            CallState::Failed(error) => centered(
                div()
                    .text_sm()
                    .text_color(t.danger)
                    .child(error.clone())
                    .into_any_element(),
            ),
            CallState::Live(live) => match (live.watching(), &self.video) {
                (Some(watching), Some(video)) => self.render_watching(watching, video, cx),
                _ => self.render_members(live.streams(), cx),
            },
        };

        v_flex()
            .size_full()
            .min_w_0()
            .child(header)
            .child(div().flex_1().min_h_0().child(body))
            .child(call_controls::bar(
                &self.call,
                &self.stream_volume,
                window,
                cx,
            ))
    }
}

#[cfg(test)]
mod tests {
    use gpui_kit::{Size, px};

    use super::{TILE_GAP, tile_layout};
    use crate::components::voice_member_card::ASPECT_RATIO;

    fn columns(count: usize, width: f32, height: f32) -> usize {
        tile_layout(count, Size::new(px(width), px(height))).0
    }

    #[test]
    fn tall_panes_stack_tiles() {
        assert_eq!(columns(3, 330., 600.), 1);
    }

    #[test]
    fn wide_panes_line_tiles_up() {
        assert_eq!(columns(3, 1040., 200.), 3);
    }

    #[test]
    fn square_panes_wrap_tiles() {
        assert_eq!(columns(3, 640., 380.), 2);
        assert_eq!(columns(4, 1000., 600.), 2);
    }

    #[test]
    fn tiles_never_overflow() {
        let (columns, width) = tile_layout(5, Size::new(px(800.), px(300.)));
        let rows = 5usize.div_ceil(columns) as f32;
        let columns = columns as f32;
        assert!(width * columns + TILE_GAP * (columns - 1.) <= 800.);
        assert!(width / ASPECT_RATIO * rows + TILE_GAP * (rows - 1.) <= 300.);
    }
}
