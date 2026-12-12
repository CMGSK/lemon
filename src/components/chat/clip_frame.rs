use std::sync::Arc;

use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use super::clip::{Clip, Playback};
use super::external_video::ExternalVideo;
use super::picture::Picture;
use super::picture_frame::PictureFrame;
use super::theater::{Stage, Theater};
use super::watched_clip::WatchedClip;
use crate::media_player::{self, FrameCanvas, MediaPlayer, PlayerState};

/// A clip in the box its still was sized for. A looping clip plays while
/// `playing`; a watched one on click. Its player, keyed by id and url, lives
/// while it is drawn or fullscreen.
#[derive(IntoElement)]
pub struct ClipFrame {
    id: ElementId,
    clip: Clip,
    playing: bool,
}

impl ClipFrame {
    pub fn new(id: impl Into<ElementId>, clip: Clip) -> Self {
        Self {
            id: id.into(),
            clip,
            playing: false,
        }
    }

    pub fn playing(mut self, playing: bool) -> Self {
        self.playing = playing;
        self
    }
}

/// Keyed state holder that NEVER calls `cx.notify()`, keeping `ClipView` alive
/// across `ChannelView` renders without subscribing `ChannelView` to video
/// state or 60 FPS frame notifications, and guarding `ClipView::sync` so
/// steady-state renders never touch `ClipView` or `MediaPlayer`.
struct ClipHost {
    view: Entity<ClipView>,
    playing: bool,
    shown: Size<Pixels>,
    scale: f32,
}

/// Isolated stateful view owning a single clip's [`MediaPlayer`] and
/// [`FrameCanvas`]. Re-renders only on state/progress changes (and never on
/// steady-state 60 FPS video frames, which repaint only [`FrameCanvas`]).
struct ClipView {
    id: ElementId,
    player: Entity<MediaPlayer>,
    canvas: Entity<FrameCanvas>,
    mode: Playback,
    still: Picture,
    page: Option<SharedString>,
    playing: bool,
    shown: Size<Pixels>,
    scale: f32,
    _player_sub: Subscription,
    _theater_sub: Subscription,
}

impl ClipView {
    #[allow(clippy::too_many_arguments)]
    fn new(
        id: ElementId,
        url: &str,
        mode: Playback,
        still: Picture,
        page: Option<SharedString>,
        playing: bool,
        scale: f32,
        cx: &mut Context<Self>,
    ) -> Self {
        let shown = still.size;
        let player = cx.new(|cx| MediaPlayer::new(url, mode, shown, scale, cx));
        let canvas = cx.new(|cx| FrameCanvas::new(&player, cx));
        let _player_sub = cx.observe(&player, |_, _, cx| cx.notify());
        let _theater_sub = cx.observe_global::<Theater>(|_, cx| cx.notify());
        if mode == Playback::Loop {
            player.update(cx, |player, cx| player.follow(playing, cx));
        }
        Self {
            id,
            player,
            canvas,
            mode,
            still,
            page,
            playing,
            shown,
            scale,
            _player_sub,
            _theater_sub,
        }
    }

    fn sync(&mut self, playing: bool, shown: Size<Pixels>, scale: f32, cx: &mut Context<Self>) {
        let mut changed = false;
        if self.shown != shown || (self.scale - scale).abs() > f32::EPSILON {
            self.shown = shown;
            self.still.size = shown;
            self.scale = scale;
            changed = true;
        }
        if !Theater::stage(cx).is_some_and(|stage| stage.player == self.player) {
            self.player
                .update(cx, |player, _| player.resize(shown, scale));
        }
        if self.mode == Playback::Loop && self.playing != playing {
            self.playing = playing;
            self.player
                .update(cx, |player, cx| player.follow(playing, cx));
            changed = true;
        }
        if changed {
            cx.notify();
        }
    }
}

impl Render for ClipView {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        // Skip duplicate inline rendering while this clip is shown fullscreen.
        if Theater::stage(cx).is_some_and(|stage| stage.player == self.player) {
            return div()
                .w(self.shown.width)
                .h(self.shown.height)
                .flex_none()
                .bg(black())
                .into_any_element();
        }
        match self.mode {
            Playback::Loop => looping(
                self.id.clone(),
                &self.player,
                &self.canvas,
                self.still.clone(),
                self.playing,
                cx,
            ),
            Playback::Watch => {
                let stage = Stage {
                    player: self.player.clone(),
                    page: self.page.clone(),
                    shown: self.shown,
                };
                WatchedClip::new(self.id.clone(), stage, self.shown, self.canvas.clone())
                    .when(self.still.has_still(), |clip| {
                        clip.still(self.still.still.clone())
                    })
                    .into_any_element()
            }
        }
    }
}

impl RenderOnce for ClipFrame {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let Clip {
            url,
            still,
            mode,
            page,
        } = self.clip;
        if !media_player::available() {
            return match mode {
                Playback::Loop => PictureFrame::new(self.id, still)
                    .radius(px(0.))
                    .playing(self.playing)
                    .into_any_element(),
                Playback::Watch => {
                    ExternalVideo::new(self.id, still, page.unwrap_or(url)).into_any_element()
                }
            };
        }
        let shown = still.size;
        let key = ElementId::NamedChild(Arc::new(self.id.clone()), url.clone());
        let scale = window.scale_factor();
        let host = window.use_keyed_state(key, cx, |_, cx| {
            let id = self.id.clone();
            let view =
                cx.new(|cx| ClipView::new(id, &url, mode, still, page, self.playing, scale, cx));
            ClipHost {
                view,
                playing: self.playing,
                shown,
                scale,
            }
        });
        let (view, needs_sync) = {
            let h = host.read(cx);
            let dirty = h.playing != self.playing
                || h.shown != shown
                || (h.scale - scale).abs() > f32::EPSILON;
            (h.view.clone(), dirty)
        };
        if needs_sync {
            host.update(cx, |h, _| {
                h.playing = self.playing;
                h.shown = shown;
                h.scale = scale;
            });
            view.update(cx, |view, cx| view.sync(self.playing, shown, scale, cx));
        }
        view.into_any_element()
    }
}

/// Frames once they come, the still until then, and the animated still if
/// the clip cannot play.
fn looping(
    id: ElementId,
    player: &Entity<MediaPlayer>,
    canvas: &Entity<FrameCanvas>,
    still: Picture,
    playing: bool,
    cx: &App,
) -> AnyElement {
    let failed = matches!(player.read(cx).state(), PlayerState::Failed(_));
    match player.read(cx).has_frame() && !failed {
        true => div()
            .id(id)
            .w(still.size.width)
            .h(still.size.height)
            .flex_none()
            .child(canvas.clone())
            .into_any_element(),
        false => PictureFrame::new(id, still)
            .radius(px(0.))
            .playing(playing && failed)
            .into_any_element(),
    }
}
