use std::rc::Rc;
use std::sync::Arc;

use tokio::sync::watch;

use gpui_kit::assets::IconName;
use gpui_kit::component::{h_flex, spinner::Spinner, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use crate::components::call_controls;
use crate::components::context_menu::stream_menu;
use crate::components::pane_header::PaneHeader;
use crate::components::stream_stats;
#[cfg(target_os = "linux")]
use crate::components::stream_surface::stream_surface;
use crate::components::stream_volume::StreamVolume;
use crate::components::voice_member_card::{self, VoiceMemberCard};
use crate::components::voice_members::{VoiceMembers, VoiceMembersChanged};
use crate::components::window_focus::WindowFocus;
use crate::design::surface::{Tip as _, capsule, icon_button};
use crate::design::tokens::Tokens;
#[cfg(target_os = "linux")]
use crate::video_surface::StreamSurface;
use crate::voice::{
    CallState, Frame, LiveStream, Nv12Frame, ParticipantIdentity, SpeakingState,
    StreamFrameChanged, StreamStatsState, StreamViewer, VoiceCall, Watching,
};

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
    speaking: Entity<SpeakingState>,
    user_menu: UserMenu,
    stream_volume: Entity<StreamVolume>,
    /// Kept while switching streams.
    show_stats: bool,
    stats_overlay: Entity<StreamStatsOverlay>,
    video: Option<Entity<StreamVideo>>,
    /// Our tile pauses a moment after the window goes to the background.
    focus: Entity<WindowFocus>,
    _subscriptions: [Subscription; 6],
}

impl VoiceView {
    pub(super) fn new(
        call: Entity<VoiceCall>,
        voice: Entity<VoiceMembers>,
        user_menu: UserMenu,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let previews = call.read(cx).previews().clone();
        let self_view = call.read(cx).self_view().clone();
        let speaking = call.read(cx).speaking_state().clone();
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
                if !this.is_watching(cx) {
                    cx.notify();
                }
            }),
            cx.observe(&speaking, |this, _, cx| {
                // While watching a stream, member tiles aren't drawn so 10 Hz
                // speaking updates need no `VoiceView` re-render.
                if !this.is_watching(cx) {
                    cx.notify();
                }
            }),
            cx.observe(&previews, |this, _, cx| {
                if !this.is_watching(cx) {
                    cx.notify();
                }
            }),
            cx.observe(&self_view, |this, _, cx| {
                if !this.is_watching(cx) {
                    cx.notify();
                }
            }),
            cx.observe(&focus, |this, _, cx| {
                if !this.is_watching(cx) {
                    cx.notify();
                }
            }),
        ];
        Self {
            stream_volume: cx.new(|cx| StreamVolume::new(call.clone(), window, cx)),
            call,
            voice,
            speaking,
            user_menu,
            show_stats: false,
            stats_overlay,
            video: None,
            focus,
            _subscriptions: subscriptions,
        }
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

    /// Lets go of the stream while the pane shows something else; it comes
    /// back on the next render.
    pub fn hide_stream(&mut self) {
        self.video = None;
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
    fn render_members(&self, streams: &[LiveStream], cx: &Context<Self>) -> AnyElement {
        let call = self.call.read(cx);
        let speaking = self.speaking.read(cx);
        let members = self.voice.read(cx).in_call(call);
        let previews = call.previews().read(cx);
        let self_view = call.self_view().read(cx);
        let cards = members
            .iter()
            .map(|member| {
                let connection_id = member.connection_id.clone();
                let is_speaking = speaking.contains(connection_id.as_ref());
                let current = call.connection_id() == Some(connection_id.as_ref());
                let card = VoiceMemberCard::new(
                    member.clone(),
                    is_speaking,
                    !current,
                    self.user_menu.clone(),
                );
                if call.live_share() == Some(connection_id.as_ref()) {
                    let paused = !self.focus.read(cx).is_focused();
                    if !paused {
                        self_view.want_next();
                    }
                    return card.own_stream(paused).preview(self_view.image());
                }
                let stream = streams
                    .iter()
                    .find(|stream| *stream.connection_id == *connection_id);
                card.when_some(stream, |card, stream| {
                    let streamer = stream.streamer.clone();
                    card.preview(previews.preview(&stream.connection_id))
                        .on_watch(cx.listener(move |this, _, _, cx| {
                            let streamer = Some(streamer.clone());
                            this.call.update(cx, |call, cx| call.watch(streamer, cx));
                        }))
                })
            })
            .collect::<Vec<_>>();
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
        let current = self.video.as_ref().map(|video| &video.read(cx).streamer);
        if streamer.as_ref() != current {
            self.video = streamer.map(|streamer| {
                cx.new(|cx| StreamVideo::new(self.call.clone(), streamer, window, cx))
            });
        }
        let t = Tokens::get(cx);
        let watching = self.is_watching(cx);
        let call = self.call.read(cx);
        let muted = t.ink_muted;
        let stats_toggle = icon_button("stats-for-nerds-toggle", IconName::ChartColumn, cx)
            .when(self.show_stats, |button| {
                capsule(button, cx).text_color(t.ink)
            })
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
            .child(call_controls::bar(&self.call, &self.stream_volume, cx))
    }
}

struct StreamVideo {
    call: Entity<VoiceCall>,
    streamer: ParticipantIdentity,
    /// The latest .filter(|frame| frame.streamer == *streamer);'s size, `None` while the stream loads.
    frame_size: Option<(u32, u32)>,
    display: Display,
    /// Keeps the stream's video coming while this view is open.
    _viewer: Option<StreamViewer>,
    _frames: Subscription,
}

enum Display {
    /// Frames go straight from the decoder to a surface of their own.
    #[cfg(target_os = "linux")]
    Surface(Rc<StreamSurface>),
    /// Without one, each frame is converted for GPUI's image atlas.
    Images(Images),
}

struct Images {
    frames: watch::Receiver<Option<Frame>>,
    drawn: Option<(Arc<Nv12Frame>, Arc<RenderImage>)>,
    _redraw: Task<()>,
}

impl StreamVideo {
    fn new(
        call: Entity<VoiceCall>,
        streamer: ParticipantIdentity,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let (frames, viewer) = match call.read(cx).state() {
            CallState::Live(live) => (live.frames(), Some(live.view_stream())),
            _ => (watch::channel(None).1, None),
        };
        let display = match Self::surface(frames.clone(), &streamer, window) {
            Some(surface) => surface,
            None => Display::Images(Images::new(frames, cx)),
        };
        cx.on_release(|this, cx| match &mut this.display {
            #[cfg(target_os = "linux")]
            Display::Surface(surface) => surface.close(cx),
            Display::Images(images) => {
                if let Some((_, image)) = images.drawn.take() {
                    cx.drop_image(image, None);
                }
            }
        })
        .detach();
        let frames = cx.subscribe(&call, |this, _, _: &StreamFrameChanged, cx| {
            this.frame_changed(cx)
        });
        let mut this = Self {
            call,
            streamer,
            frame_size: None,
            display,
            _viewer: viewer,
            _frames: frames,
        };
        this.frame_size = this.current_size(cx);
        this
    }

    #[cfg(target_os = "linux")]
    fn surface(
        frames: watch::Receiver<Option<Frame>>,
        streamer: &ParticipantIdentity,
        window: &mut Window,
    ) -> Option<Display> {
        match StreamSurface::new(window, frames, streamer.clone()) {
            Ok(surface) => Some(Display::Surface(Rc::new(surface))),
            Err(error) => {
                eprintln!("stream surface: unavailable, drawing frames as images: {error:#}");
                None
            }
        }
    }

    #[cfg(not(target_os = "linux"))]
    fn surface(
        _: watch::Receiver<Option<Frame>>,
        _: &ParticipantIdentity,
        _: &mut Window,
    ) -> Option<Display> {
        None
    }

    fn current_size(&self, cx: &App) -> Option<(u32, u32)> {
        match self.call.read(cx).state() {
            CallState::Live(live) => live.frame_size(),
            _ => None,
        }
    }

    /// The surface draws frames on its own, so it only needs a new layout
    /// when the stream appears, goes, or changes size.
    fn frame_changed(&mut self, cx: &mut Context<Self>) {
        let size = self.current_size(cx);
        if size == self.frame_size {
            return;
        }
        #[cfg(target_os = "linux")]
        if let (Display::Surface(surface), None) = (&self.display, size) {
            surface.hide();
        }
        self.frame_size = size;
        cx.notify();
    }
}

impl Images {
    /// Redraws on every frame, as each one becomes an image GPUI paints.
    fn new(frames: watch::Receiver<Option<Frame>>, cx: &mut Context<StreamVideo>) -> Self {
        let mut changes = frames.clone();
        let redraw = cx.spawn(async move |this, cx| {
            while changes.changed().await.is_ok() {
                if this.update(cx, |_, cx| cx.notify()).is_err() {
                    break;
                }
            }
        });
        Self {
            frames,
            drawn: None,
            _redraw: redraw,
        }
    }

    /// Converts the newest frame of `streamer` unless it is the one drawn
    /// already.
    fn swap_drawn(
        &mut self,
        streamer: &ParticipantIdentity,
        window: &mut Window,
        cx: &mut App,
    ) -> Option<Arc<RenderImage>> {
        let frame = self
            .frames
            .borrow()
            .clone()
            .filter(|frame| frame.streamer == *streamer);
        let same = match (&frame, &self.drawn) {
            (Some(frame), Some((planes, _))) => Arc::ptr_eq(&frame.planes, planes),
            (None, None) => true,
            _ => false,
        };
        if !same {
            let next = frame.map(|frame| {
                let image = frame.planes.to_render_image();
                frame.request_next();
                (frame.planes.clone(), image)
            });
            if let Some((_, previous)) = std::mem::replace(&mut self.drawn, next) {
                cx.drop_image(previous, Some(window));
            }
        }
        self.drawn.as_ref().map(|(_, image)| image.clone())
    }
}

impl Render for StreamVideo {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        match (&mut self.display, self.frame_size) {
            #[cfg(target_os = "linux")]
            (Display::Surface(surface), Some(size)) => {
                stream_surface(surface.clone(), size).into_any_element()
            }
            #[cfg(target_os = "linux")]
            (Display::Surface(_), None) => Spinner::new().into_any_element(),
            (Display::Images(images), _) => match images.swap_drawn(&self.streamer, window, cx) {
                Some(image) => img(ImageSource::Render(image))
                    .size_full()
                    .object_fit(ObjectFit::Contain)
                    .into_any_element(),
                None => Spinner::new().into_any_element(),
            },
        }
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
