mod placement;

use std::time::Instant;

use gpui_kit::assets::IconName;
use gpui_kit::component::{h_flex, v_flex};
use gpui_kit::*;

use self::placement::Placement;
use crate::call::members::{VoiceMembers, VoiceMembersChanged};
use crate::call::{CallState, StreamFrameChanged, VoiceCall};
use crate::context_menu::stream_menu;
use crate::stream::video::StreamVideo;
use lemon_components::button::IconButton;
use lemon_theme::motion::{self, Ramp};
use lemon_theme::surface::raised;
use lemon_theme::tokens::{TextSize, Tokens};

const PIP_WIDTH: f32 = 320.;
const PIP_HEADER: f32 = 30.;
const DEFAULT_VIDEO_HEIGHT: f32 = 180.;
const MIN_VIDEO_HEIGHT: f32 = 135.;
const MAX_VIDEO_HEIGHT: f32 = 220.;

pub(crate) struct ExpandPip;

pub(crate) struct StreamPip {
    call: Entity<VoiceCall>,
    voice: Entity<VoiceMembers>,
    video: Option<Entity<StreamVideo>>,
    active: bool,
    placement: Placement,
    appear: Ramp,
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
            placement: Placement::default(),
            appear: Ramp::new(1., 1., motion::STANDARD, Instant::now()),
            _subscriptions: subscriptions,
        }
    }

    pub(crate) fn activate(&mut self, video: Option<Entity<StreamVideo>>, cx: &mut Context<Self>) {
        let was_active = self.active;
        self.active = true;
        if let Some(video) = video {
            self.video = Some(video);
        }
        self.reconcile_watching(cx);
        if !was_active && self.is_visible(cx) {
            self.appear = Ramp::new(0., 1., motion::STANDARD, Instant::now());
        }
        cx.notify();
    }

    pub(crate) fn deactivate(&mut self, cx: &mut Context<Self>) -> Option<Entity<StreamVideo>> {
        self.active = false;
        self.placement.rest();
        let video = self.video.take();
        cx.notify();
        video
    }

    fn is_visible(&self, cx: &App) -> bool {
        self.active && self.watching_streamer(cx).is_some()
    }

    fn watching_streamer(&self, cx: &App) -> Option<lemon_voice::ParticipantIdentity> {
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
            self.placement.rest();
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
        self.placement.grab(cursor, self.card_size(cx));
        cx.notify();
    }

    fn update_drag(&mut self, cursor: Point<Pixels>, cx: &mut Context<Self>) {
        self.placement.drag(cursor, self.card_size(cx));
        cx.notify();
    }

    fn finish_drag(&mut self, cx: &mut Context<Self>) {
        self.placement
            .release(self.card_size(cx), cx.reduce_motion());
        cx.notify();
    }

    fn current_video(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<Entity<StreamVideo>> {
        let Some(streamer) = self.watching_streamer(cx) else {
            self.video = None;
            return None;
        };
        let current = self.video.as_ref().map(|video| video.read(cx).streamer());
        if current != Some(&streamer) {
            self.video =
                Some(cx.new(|cx| StreamVideo::new(self.call.clone(), streamer, window, cx)));
        }
        self.video.clone()
    }

    fn render_mute(&self, cx: &App) -> Option<IconButton> {
        let audio = self.call.read(cx).stream_audio()?;
        let muted = audio.muted || audio.volume == 0;
        let (icon, label) = match audio.volume {
            _ if muted => (IconName::VolumeX, "Unmute stream"),
            ..50 => (IconName::Volume1, "Mute stream"),
            _ => (IconName::Volume2, "Mute stream"),
        };
        let call = self.call.clone();
        Some(
            IconButton::new("pip-mute", icon, label)
                .small()
                .on_click(move |_, _, cx| {
                    call.update(cx, |call, cx| call.toggle_stream_mute(cx));
                }),
        )
    }

    fn render_header(&self, cx: &Context<Self>) -> impl IntoElement {
        let t = Tokens::get(cx);
        let call = self.call.clone();
        let title = h_flex()
            .flex_1()
            .min_w_0()
            .gap(px(6.))
            .items_center()
            .child(div().size(px(7.)).flex_none().rounded_full().bg(t.danger))
            .child(
                div()
                    .min_w_0()
                    .truncate()
                    .text_size(TextSize::Caption)
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(t.ink)
                    .child(self.streamer_name(cx)),
            );
        let buttons = h_flex()
            .flex_none()
            .gap(px(2.))
            .items_center()
            .children(self.render_mute(cx))
            .child(
                IconButton::new("pip-expand", IconName::Maximize, "Return to call")
                    .small()
                    .on_click(cx.listener(|_, _, _, cx| cx.emit(ExpandPip))),
            )
            .child(
                IconButton::new("pip-close", IconName::Close, "Stop watching")
                    .small()
                    .on_click(move |_, _, cx| call.update(cx, |call, cx| call.watch(None, cx))),
            );
        h_flex()
            .id("pip-header")
            .h(px(PIP_HEADER))
            .w_full()
            .pl(px(10.))
            .pr(px(4.))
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
            .child(title)
            .child(buttons)
    }

    fn render_video(&self, video: Entity<StreamVideo>, cx: &Context<Self>) -> impl IntoElement {
        let streamer = video.read(cx).streamer().clone();
        let trigger = stream_menu(
            div()
                .id(("pip-video-trigger", video.entity_id()))
                .absolute()
                .inset_0()
                .cursor_pointer()
                .on_click(cx.listener(|_, _, _, cx| cx.emit(ExpandPip))),
            &self.call,
            &streamer,
        );
        div()
            .relative()
            .w(px(PIP_WIDTH))
            .h(px(self.video_height(cx)))
            .bg(black())
            .flex()
            .items_center()
            .justify_center()
            .child(video)
            .child(deferred(trigger))
    }

    fn render_drag_catcher(&self, cx: &Context<Self>) -> Option<Deferred> {
        self.placement.is_dragged().then(|| {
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
        })
    }
}

impl Render for StreamPip {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if !self.active {
            return Empty.into_any_element();
        }
        let Some(video) = self.current_video(window, cx) else {
            return Empty.into_any_element();
        };
        let opacity = self.appear.sample(window, cx);
        let size = self.card_size(cx);
        self.placement.advance(size, cx.reduce_motion());
        if self.placement.is_snapping() {
            window.request_animation_frame();
        }

        let card = raised(cx)
            .id("stream-pip-card")
            .w(px(PIP_WIDTH))
            .overflow_hidden()
            .occlude()
            .opacity(opacity)
            .child(
                v_flex()
                    .w_full()
                    .child(self.render_header(cx))
                    .child(self.render_video(video, cx)),
            );
        let container = self.placement.container();
        let measure = canvas(move |bounds, _, _| container.set(bounds), |_, _, _, _| {})
            .absolute()
            .inset_0();
        div()
            .absolute()
            .inset_0()
            .child(measure)
            .child(self.placement.place(div().absolute(), size).child(card))
            .children(self.render_drag_catcher(cx))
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

#[cfg(test)]
mod tests {
    use super::{DEFAULT_VIDEO_HEIGHT, MAX_VIDEO_HEIGHT, MIN_VIDEO_HEIGHT, pip_video_height};

    #[test]
    fn fits_pip_height_to_aspect_within_bounds() {
        assert_eq!(pip_video_height(None), DEFAULT_VIDEO_HEIGHT);
        assert_eq!(pip_video_height(Some((1920, 1080))), 180.);
        assert_eq!(pip_video_height(Some((3440, 1440))), MIN_VIDEO_HEIGHT);
        assert_eq!(pip_video_height(Some((1080, 1920))), MAX_VIDEO_HEIGHT);
    }
}
