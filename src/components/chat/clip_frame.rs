use std::sync::Arc;

use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use super::clip::{Clip, Playback};
use super::external_video::ExternalVideo;
use super::gif_badge::gif_badge;
use super::image_preview::{ImagePreviewHandler, previewable};
use super::picture::Picture;
use super::picture_frame::PictureFrame;
use super::theater::{Stage, Theater};
use super::watched_clip::WatchedClip;
use crate::media_player::{self, FrameCanvas, MediaPlayer, PlayerState};

/// A clip in the box its still was sized for. A looping clip plays while
/// `playing`; a watched one on click. Its player, keyed by id and url, lives
/// while it is drawn or fullscreen. A looping clip is a GIF: it wears the
/// badge and opens in the viewer on click.
#[derive(IntoElement)]
pub struct ClipFrame {
    id: ElementId,
    clip: Clip,
    playing: bool,
    on_preview: Option<ImagePreviewHandler>,
    shown_radius: Pixels,
}

impl ClipFrame {
    pub fn new(id: impl Into<ElementId>, clip: Clip) -> Self {
        Self {
            id: id.into(),
            clip,
            playing: false,
            on_preview: None,
            shown_radius: px(0.),
        }
    }

    pub fn playing(mut self, playing: bool) -> Self {
        self.playing = playing;
        self
    }

    /// The corners the clip shows, when something drawn over it rounds it.
    /// The viewer opens from and closes into them.
    pub fn shown_radius(mut self, radius: Pixels) -> Self {
        self.shown_radius = radius;
        self
    }

    /// Opens a looping clip's still in the viewer. A watched clip has its
    /// own player.
    pub fn on_preview(mut self, handler: Option<ImagePreviewHandler>) -> Self {
        self.on_preview = handler;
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
                        clip.still(self.still.thumbnail(self.scale, false))
                    })
                    .into_any_element()
            }
        }
    }
}

impl RenderOnce for ClipFrame {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        match self.clip.mode {
            Playback::Loop => {
                let (id, url, still) = (
                    self.id.clone(),
                    self.clip.url.clone(),
                    self.clip.still.clone(),
                );
                let (on_preview, radius) = (self.on_preview.clone(), self.shown_radius);
                let clip = self.player(window, cx);
                gif(id, url, &still, radius, on_preview, clip, window, cx).into_any_element()
            }
            Playback::Watch => self.player(window, cx),
        }
    }
}

impl ClipFrame {
    /// The clip in its player, or the still where none can play.
    fn player(self, window: &mut Window, cx: &mut App) -> AnyElement {
        let Clip {
            url,
            still,
            mode,
            page,
        } = self.clip;
        let Some(available) = media_player::video_support(cx) else {
            return PictureFrame::new(self.id, still)
                .radius(px(0.))
                .gif_badge(false)
                .into_any_element();
        };
        if !available {
            return match mode {
                Playback::Loop => PictureFrame::new(self.id, still)
                    .radius(px(0.))
                    .playing(self.playing)
                    .gif_badge(false)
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
            .gif_badge(false)
            .into_any_element(),
    }
}

#[allow(clippy::too_many_arguments)]
/// A looping clip as a GIF: badged, and opening its still in the viewer.
fn gif(
    id: ElementId,
    url: SharedString,
    still: &Picture,
    radius: Pixels,
    on_preview: Option<ImagePreviewHandler>,
    clip: AnyElement,
    window: &mut Window,
    cx: &mut App,
) -> Stateful<Div> {
    let frame = div()
        .id(id.clone())
        .w(still.size.width)
        .h(still.size.height)
        .flex_none()
        .relative()
        .child(clip)
        .child(gif_badge(cx));
    let key = ElementId::NamedChild(Arc::new(id), url);
    previewable(frame, key, still, radius, on_preview, window, cx)
}

#[cfg(test)]
mod tests {
    use std::cell::RefCell;
    use std::rc::Rc;

    use gpui_kit::base::Root;
    use gpui_kit::{
        AppContext as _, Context, IntoElement, Modifiers, MouseButton, ParentElement as _, Render,
        Styled as _, TestAppContext, Window, div, point, px, size,
    };

    use super::super::clip::{Clip, Playback};
    use super::super::image_preview::{ImagePreview, ImagePreviewHandler};
    use super::super::picture::Picture;
    use super::ClipFrame;
    use crate::settings::AppSettings;

    struct Gif {
        opened: Rc<RefCell<Option<ImagePreview>>>,
    }

    impl Render for Gif {
        fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
            let opened = self.opened.clone();
            let still = Picture {
                name: "cat.gif".into(),
                source: "file:///nowhere/cat.webp".into(),
                request: None,
                animated: true,
                size: size(px(200.), px(100.)),
                full: Some("file:///nowhere/cat.gif".into()),
                natural: Some(size(px(498.), px(249.))),
            };
            let clip = Clip {
                url: "file:///nowhere/cat.mp4".into(),
                still,
                mode: Playback::Loop,
                page: None,
            };
            let on_preview: ImagePreviewHandler = Rc::new(move |preview, _| {
                *opened.borrow_mut() = Some(preview);
            });
            div()
                .size_full()
                .pt(px(40.))
                .pl(px(30.))
                .child(ClipFrame::new("gif", clip).on_preview(Some(on_preview)))
        }
    }

    #[gpui_kit::test]
    fn clicking_a_gif_clip_opens_it_from_where_it_sits(cx: &mut TestAppContext) {
        cx.update(|cx| {
            gpui_kit::init(cx);
            AppSettings::default().install(cx);
        });
        let opened = Rc::new(RefCell::new(None));
        let (_, cx) = cx.add_window_view(|window, cx| {
            let view = cx.new(|_| Gif {
                opened: opened.clone(),
            });
            Root::new(view, window, cx)
        });
        cx.update(|window, cx| window.draw(cx).clear(cx));

        let center = point(px(130.), px(90.));
        cx.simulate_mouse_move(center, None, Modifiers::default());
        cx.simulate_mouse_down(center, MouseButton::Left, Modifiers::default());
        cx.simulate_mouse_up(center, MouseButton::Left, Modifiers::default());

        let preview = opened.borrow_mut().take().expect("the GIF opens");
        assert_eq!(preview.full_size_url, "file:///nowhere/cat.gif");
        assert_eq!(preview.size, size(px(498.), px(249.)));
        let shape = cx
            .update(|_, cx| preview.origin.shape(cx))
            .expect("it opens from its thumbnail");
        assert_eq!(shape.bounds.size, size(px(200.), px(100.)));
        assert_eq!(shape.bounds.origin, point(px(30.), px(40.)));
    }
}
