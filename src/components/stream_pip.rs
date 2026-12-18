use std::cell::Cell;
use std::rc::Rc;
use std::time::{Duration, Instant};

use gpui_kit::assets::IconName;
use gpui_kit::component::{h_flex, v_flex};
use gpui_kit::*;

use crate::components::context_menu::stream_menu;
use crate::components::stream_video::StreamVideo;
use crate::components::voice_members::{VoiceMembers, VoiceMembersChanged};
use crate::design::surface::{Tip as _, icon_button, raised};
use crate::design::tokens::Tokens;
use crate::voice::{CallState, StreamFrameChanged, VoiceCall};

const PIP_WIDTH: f32 = 320.;
const PIP_HEADER: f32 = 30.;
const DEFAULT_VIDEO_HEIGHT: f32 = 180.;
const MIN_VIDEO_HEIGHT: f32 = 135.;
const MAX_VIDEO_HEIGHT: f32 = 220.;
/// Inset from every window edge when snapped to a corner or clamped during drag.
const EDGE_INSET: f32 = 16.;

const SNAP_STIFFNESS: f32 = 420.;
const SNAP_DAMPING: f32 = 30.;
const APPEAR_DURATION: Duration = Duration::from_millis(160);

/// Emitted when the user clicks the PiP stream or its expand button to return
/// to the full voice call view.
pub(crate) struct ExpandPip;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Corner {
    TopLeft,
    TopRight,
    BottomLeft,
    BottomRight,
}

struct Drag {
    /// Cursor offset from the card's top-left corner at mouse-down.
    grab: Point<f32>,
    /// Current card top-left relative to the chat container.
    pos: Point<f32>,
}

struct Snap {
    pos: Point<f32>,
    vel: Point<f32>,
    last_frame: Instant,
}

/// Floating, draggable Picture-in-Picture player for a watched voice stream
/// while the user browses text channels. Reuses `VoiceView`'s `StreamVideo`
/// entity so switching between call and chat never drops the video track or
/// tears down the native composition surface.
pub(crate) struct StreamPip {
    call: Entity<VoiceCall>,
    voice: Entity<VoiceMembers>,
    video: Option<Entity<StreamVideo>>,
    active: bool,
    corner: Corner,
    container: Rc<Cell<Bounds<Pixels>>>,
    drag: Option<Drag>,
    snap: Option<Snap>,
    appeared_at: Option<Instant>,
    _subscriptions: [Subscription; 4],
}

impl EventEmitter<ExpandPip> for StreamPip {}

impl StreamPip {
    pub(crate) fn new(
        call: Entity<VoiceCall>,
        voice: Entity<VoiceMembers>,
        cx: &mut Context<Self>,
    ) -> Self {
        let audio_state = call.read(cx).stream_audio_state().clone();
        let subscriptions = [
            cx.observe(&call, |this, _, cx| {
                this.reconcile_watching(cx);
                if this.active {
                    cx.notify();
                }
            }),
            cx.subscribe(&call, |this, _, _: &StreamFrameChanged, cx| {
                if this.is_visible(cx) {
                    cx.notify();
                }
            }),
            cx.observe(&audio_state, |this, _, cx| {
                if this.is_visible(cx) {
                    cx.notify();
                }
            }),
            cx.subscribe(&voice, |this, _, event: &VoiceMembersChanged, cx| {
                if this.is_visible(cx) && event.affects_channel(this.call.read(cx).channel_id()) {
                    cx.notify();
                }
            }),
        ];
        Self {
            call,
            voice,
            video: None,
            active: false,
            corner: Corner::BottomRight,
            container: Rc::new(Cell::new(Bounds::default())),
            drag: None,
            snap: None,
            appeared_at: None,
            _subscriptions: subscriptions,
        }
    }

    /// Activates PiP when leaving the call pane, adopting `VoiceView`'s live
    /// `StreamVideo` if one was already presenting.
    pub(crate) fn activate(&mut self, video: Option<Entity<StreamVideo>>, cx: &mut Context<Self>) {
        let was_active = self.active;
        self.active = true;
        if let Some(video) = video {
            self.video = Some(video);
        }
        self.reconcile_watching(cx);
        if !was_active && self.is_visible(cx) {
            self.appeared_at = Some(Instant::now());
        }
        cx.notify();
    }

    /// Deactivates PiP when returning to the call pane and hands back the live
    /// `StreamVideo` so `VoiceView` resumes seamlessly.
    pub(crate) fn deactivate(&mut self, cx: &mut Context<Self>) -> Option<Entity<StreamVideo>> {
        self.active = false;
        self.drag = None;
        self.snap = None;
        self.appeared_at = None;
        let video = self.video.take();
        cx.notify();
        video
    }

    fn is_visible(&self, cx: &App) -> bool {
        self.active && self.watching_streamer(cx).is_some()
    }

    fn watching_streamer(&self, cx: &App) -> Option<crate::voice::ParticipantIdentity> {
        match self.call.read(cx).state() {
            CallState::Live(live) => live.watching().map(|watching| watching.streamer.clone()),
            _ => None,
        }
    }

    fn streamer_name(&self, cx: &App) -> SharedString {
        let call = self.call.read(cx);
        let channel = call.channel_id();
        let connection_id = match call.state() {
            CallState::Live(live) => live.watching().and_then(|watching| {
                live.streams()
                    .iter()
                    .find(|stream| stream.streamer == watching.streamer)
                    .map(|stream| stream.connection_id.as_str())
            }),
            _ => None,
        };
        connection_id
            .and_then(|id| self.voice.read(cx).member_name(channel, id))
            .unwrap_or_else(|| "Live stream".into())
    }

    fn reconcile_watching(&mut self, cx: &App) {
        let watching = self.watching_streamer(cx);
        let current = self.video.as_ref().map(|v| v.read(cx).streamer());
        if watching.as_ref() != current {
            self.video = None;
            self.drag = None;
            self.snap = None;
        }
    }

    fn video_height(&self, cx: &App) -> f32 {
        let size = self
            .video
            .as_ref()
            .and_then(|video| video.read(cx).frame_size());
        pip_video_height(size)
    }

    fn card_size(&self, cx: &App) -> Size<f32> {
        Size::new(PIP_WIDTH, PIP_HEADER + self.video_height(cx))
    }

    fn begin_drag(&mut self, cursor: Point<Pixels>, cx: &mut Context<Self>) {
        let container = self.container.get();
        let container_size = Size::new(
            f32::from(container.size.width),
            f32::from(container.size.height),
        );
        if container_size.width <= 0. || container_size.height <= 0. {
            return;
        }
        let card = self.card_size(cx);
        let current = self
            .snap
            .take()
            .map(|snap| snap.pos)
            .unwrap_or_else(|| corner_pos(self.corner, container_size, card));
        let rel = Point::new(
            f32::from(cursor.x - container.origin.x),
            f32::from(cursor.y - container.origin.y),
        );
        self.drag = Some(Drag {
            grab: Point::new(rel.x - current.x, rel.y - current.y),
            pos: current,
        });
        cx.notify();
    }

    fn update_drag(&mut self, cursor: Point<Pixels>, cx: &mut Context<Self>) {
        let container = self.container.get();
        let container_size = Size::new(
            f32::from(container.size.width),
            f32::from(container.size.height),
        );
        let card = self.card_size(cx);
        let Some(drag) = &mut self.drag else {
            return;
        };
        let rel_x = f32::from(cursor.x - container.origin.x) - drag.grab.x;
        let rel_y = f32::from(cursor.y - container.origin.y) - drag.grab.y;
        drag.pos = clamp_pos(Point::new(rel_x, rel_y), container_size, card);
        cx.notify();
    }

    fn finish_drag(&mut self, cx: &mut Context<Self>) {
        let Some(drag) = self.drag.take() else {
            return;
        };
        let container = self.container.get();
        let container_size = Size::new(
            f32::from(container.size.width),
            f32::from(container.size.height),
        );
        let card = self.card_size(cx);
        self.corner = nearest_corner(drag.pos, container_size, card);
        if cx.reduce_motion() {
            self.snap = None;
        } else {
            self.snap = Some(Snap {
                pos: drag.pos,
                vel: Point::new(0., 0.),
                last_frame: Instant::now(),
            });
        }
        cx.notify();
    }

    fn advance_snap(&mut self, window: &mut Window, cx: &App) -> Option<Point<f32>> {
        if cx.reduce_motion() {
            self.snap = None;
            return None;
        }
        let container = self.container.get();
        let container_size = Size::new(
            f32::from(container.size.width),
            f32::from(container.size.height),
        );
        let card = self.card_size(cx);
        let target = corner_pos(self.corner, container_size, card);
        let snap = self.snap.as_mut()?;
        let now = Instant::now();
        let dt = now
            .saturating_duration_since(snap.last_frame)
            .as_secs_f32()
            .min(1. / 30.);
        snap.last_frame = now;
        if dt > 0. {
            let ax = (target.x - snap.pos.x) * SNAP_STIFFNESS - snap.vel.x * SNAP_DAMPING;
            let ay = (target.y - snap.pos.y) * SNAP_STIFFNESS - snap.vel.y * SNAP_DAMPING;
            snap.vel.x += ax * dt;
            snap.vel.y += ay * dt;
            snap.pos.x += snap.vel.x * dt;
            snap.pos.y += snap.vel.y * dt;
        }
        let dx = (target.x - snap.pos.x).abs();
        let dy = (target.y - snap.pos.y).abs();
        let speed = snap.vel.x.hypot(snap.vel.y);
        if dx < 0.5 && dy < 0.5 && speed < 4.0 {
            self.snap = None;
            None
        } else {
            window.request_animation_frame();
            Some(snap.pos)
        }
    }

    fn appear_opacity(&mut self, window: &mut Window, cx: &App) -> f32 {
        let Some(started) = self.appeared_at else {
            return 1.;
        };
        if cx.reduce_motion() {
            self.appeared_at = None;
            return 1.;
        }
        let t = (started.elapsed().as_secs_f32() / APPEAR_DURATION.as_secs_f32()).clamp(0., 1.);
        if t >= 1. {
            self.appeared_at = None;
            1.
        } else {
            window.request_animation_frame();
            let inv = 1. - t;
            1. - inv * inv * inv
        }
    }
}

impl Render for StreamPip {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if !self.active {
            return Empty.into_any_element();
        }
        let Some(streamer) = self.watching_streamer(cx) else {
            self.video = None;
            return Empty.into_any_element();
        };
        let current = self.video.as_ref().map(|v| v.read(cx).streamer());
        if current != Some(&streamer) {
            self.video = Some(
                cx.new(|cx| StreamVideo::new(self.call.clone(), streamer.clone(), window, cx)),
            );
        }
        let Some(video) = self.video.clone() else {
            return Empty.into_any_element();
        };

        let opacity = self.appear_opacity(window, cx);
        let floating_pos = self
            .drag
            .as_ref()
            .map(|drag| drag.pos)
            .or_else(|| self.advance_snap(window, cx));

        let t = Tokens::get(cx);
        let video_h = self.video_height(cx);
        let name = self.streamer_name(cx);
        let audio = self.call.read(cx).stream_audio();

        let mute_button = audio.map(|audio| {
            let muted = audio.muted || audio.volume == 0;
            let icon = if muted {
                IconName::VolumeX
            } else if audio.volume < 50 {
                IconName::Volume1
            } else {
                IconName::Volume2
            };
            let call = self.call.clone();
            icon_button("pip-mute", icon, cx)
                .size(px(22.))
                .tip(if muted {
                    "Unmute stream"
                } else {
                    "Mute stream"
                })
                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                .on_click(move |_, _, cx| {
                    call.update(cx, |call, cx| call.toggle_stream_mute(cx));
                })
        });

        let expand_button = icon_button("pip-expand", IconName::Maximize, cx)
            .size(px(22.))
            .tip("Return to call")
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .on_click(cx.listener(|_, _, _, cx| cx.emit(ExpandPip)));

        let stop_call = self.call.clone();
        let close_button = icon_button("pip-close", IconName::Close, cx)
            .size(px(22.))
            .tip("Stop watching")
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .on_click(move |_, _, cx| {
                stop_call.update(cx, |call, cx| call.watch(None, cx));
            });

        let header = h_flex()
            .id("pip-header")
            .h(px(PIP_HEADER))
            .w_full()
            .px(px(10.))
            .gap(px(6.))
            .items_center()
            .justify_between()
            .cursor_grab()
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, event: &MouseDownEvent, _, cx| {
                    cx.stop_propagation();
                    this.begin_drag(event.position, cx);
                }),
            )
            .child(
                h_flex()
                    .flex_1()
                    .min_w_0()
                    .gap(px(6.))
                    .items_center()
                    .child(div().size(px(7.)).flex_none().rounded_full().bg(t.danger))
                    .child(
                        div()
                            .min_w_0()
                            .truncate()
                            .text_size(px(12.))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(t.ink)
                            .child(name),
                    ),
            )
            .child(
                h_flex()
                    .flex_none()
                    .gap(px(2.))
                    .items_center()
                    .children(mute_button)
                    .child(expand_button)
                    .child(close_button),
            );

        // Native video covers base-layer hitboxes, so a deferred trigger sits
        // over the video rectangle to support click-to-expand and right-click.
        let video_trigger = deferred(stream_menu(
            div()
                .id(("pip-video-trigger", video.entity_id()))
                .absolute()
                .inset_0()
                .cursor_pointer()
                .on_click(cx.listener(|_, _, _, cx| cx.emit(ExpandPip))),
            &self.call,
            &streamer,
        ));

        let viewport = div()
            .relative()
            .w(px(PIP_WIDTH))
            .h(px(video_h))
            .bg(black())
            .flex()
            .items_center()
            .justify_center()
            .child(video)
            .child(video_trigger);

        let card = raised(cx)
            .id("stream-pip-card")
            .w(px(PIP_WIDTH))
            .overflow_hidden()
            .occlude()
            .opacity(opacity)
            .child(v_flex().w_full().child(header).child(viewport));

        let positioned = match floating_pos {
            Some(pos) => div().absolute().left(px(pos.x)).top(px(pos.y)).child(card),
            None => match self.corner {
                Corner::TopLeft => div()
                    .absolute()
                    .left(px(EDGE_INSET))
                    .top(px(EDGE_INSET))
                    .child(card),
                Corner::TopRight => div()
                    .absolute()
                    .right(px(EDGE_INSET))
                    .top(px(EDGE_INSET))
                    .child(card),
                Corner::BottomLeft => div()
                    .absolute()
                    .left(px(EDGE_INSET))
                    .bottom(px(EDGE_INSET))
                    .child(card),
                Corner::BottomRight => div()
                    .absolute()
                    .right(px(EDGE_INSET))
                    .bottom(px(EDGE_INSET))
                    .child(card),
            },
        };

        let container_cell = self.container.clone();
        let measure = canvas(
            move |bounds, _, _| {
                container_cell.set(bounds);
            },
            |_, _, _, _| {},
        )
        .absolute()
        .inset_0();

        let dragging = self.drag.is_some();
        let drag_catcher = dragging.then(|| {
            deferred(
                div()
                    .id("pip-drag-catcher")
                    .absolute()
                    .inset_0()
                    .cursor_grabbing()
                    .on_mouse_move(cx.listener(|this, event: &MouseMoveEvent, _, cx| {
                        if event.dragging() {
                            this.update_drag(event.position, cx);
                        } else {
                            this.finish_drag(cx);
                        }
                    }))
                    .on_mouse_up(
                        MouseButton::Left,
                        cx.listener(|this, _, _, cx| this.finish_drag(cx)),
                    ),
            )
            .with_priority(1)
        });

        div()
            .absolute()
            .inset_0()
            .child(measure)
            .child(positioned)
            .children(drag_catcher)
            .into_any_element()
    }
}

fn pip_video_height(frame_size: Option<(u32, u32)>) -> f32 {
    match frame_size {
        Some((w, h)) if w > 0 && h > 0 => {
            (PIP_WIDTH * h as f32 / w as f32).clamp(MIN_VIDEO_HEIGHT, MAX_VIDEO_HEIGHT)
        }
        _ => DEFAULT_VIDEO_HEIGHT,
    }
}

fn corner_pos(corner: Corner, container: Size<f32>, card: Size<f32>) -> Point<f32> {
    let left = EDGE_INSET;
    let right = (container.width - EDGE_INSET - card.width).max(EDGE_INSET);
    let top = EDGE_INSET;
    let bottom = (container.height - EDGE_INSET - card.height).max(EDGE_INSET);
    match corner {
        Corner::TopLeft => Point::new(left, top),
        Corner::TopRight => Point::new(right, top),
        Corner::BottomLeft => Point::new(left, bottom),
        Corner::BottomRight => Point::new(right, bottom),
    }
}

fn clamp_pos(pos: Point<f32>, container: Size<f32>, card: Size<f32>) -> Point<f32> {
    let max_x = (container.width - EDGE_INSET - card.width).max(EDGE_INSET);
    let max_y = (container.height - EDGE_INSET - card.height).max(EDGE_INSET);
    Point::new(
        pos.x.clamp(EDGE_INSET, max_x),
        pos.y.clamp(EDGE_INSET, max_y),
    )
}

fn nearest_corner(pos: Point<f32>, container: Size<f32>, card: Size<f32>) -> Corner {
    let corners = [
        Corner::TopLeft,
        Corner::TopRight,
        Corner::BottomLeft,
        Corner::BottomRight,
    ];
    corners
        .into_iter()
        .min_by(|&a, &b| {
            let pa = corner_pos(a, container, card);
            let pb = corner_pos(b, container, card);
            let da = (pos.x - pa.x).hypot(pos.y - pa.y);
            let db = (pos.x - pb.x).hypot(pos.y - pb.y);
            da.total_cmp(&db)
        })
        .unwrap_or(Corner::BottomRight)
}

#[cfg(test)]
mod tests {
    use gpui_kit::{Point, Size};

    use super::{
        Corner, DEFAULT_VIDEO_HEIGHT, MAX_VIDEO_HEIGHT, MIN_VIDEO_HEIGHT, nearest_corner,
        pip_video_height,
    };

    #[test]
    fn fits_pip_height_to_aspect_within_bounds() {
        assert_eq!(pip_video_height(None), DEFAULT_VIDEO_HEIGHT);
        assert_eq!(pip_video_height(Some((1920, 1080))), 180.);
        assert_eq!(pip_video_height(Some((3440, 1440))), MIN_VIDEO_HEIGHT);
        assert_eq!(pip_video_height(Some((1080, 1920))), MAX_VIDEO_HEIGHT);
    }

    #[test]
    fn snaps_to_nearest_corner_of_chat_sheet() {
        let container = Size::new(1000., 800.);
        let card = Size::new(320., 210.);
        assert_eq!(
            nearest_corner(Point::new(40., 70.), container, card),
            Corner::TopLeft
        );
        assert_eq!(
            nearest_corner(Point::new(620., 80.), container, card),
            Corner::TopRight
        );
        assert_eq!(
            nearest_corner(Point::new(50., 500.), container, card),
            Corner::BottomLeft
        );
        assert_eq!(
            nearest_corner(Point::new(640., 520.), container, card),
            Corner::BottomRight
        );
    }
}
