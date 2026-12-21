use std::time::Duration;

use gpui_kit::*;

use crate::chat::{Stage, Theater, WatchedClip};
use crate::media::player::FrameCanvas;
use lemon_components::overlay::{self, OverlayCloseRequested};

const RESIZE_DEBOUNCE: Duration = Duration::from_millis(80);

pub(crate) struct VideoOverlay {
    stage: Stage,
    canvas: Entity<FrameCanvas>,
    focus: FocusHandle,
    fitted: Option<(Size<Pixels>, f32)>,
    pending_resize: Option<Task<()>>,
    _player: Subscription,
    _bounds: Subscription,
}

impl EventEmitter<OverlayCloseRequested> for VideoOverlay {}

impl VideoOverlay {
    pub(crate) fn new(
        stage: Stage,
        focus: FocusHandle,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        cx.on_release(|_, cx| Theater::leave(cx)).detach();
        let canvas = cx.new(|cx| FrameCanvas::new(&stage.player, cx));
        Self {
            _player: cx.observe(&stage.player, |_, _, cx| cx.notify()),
            _bounds: cx.observe_window_bounds(window, |_, _, cx| cx.notify()),
            stage,
            canvas,
            focus,
            fitted: None,
            pending_resize: None,
        }
    }

    fn fit(&mut self, window: &Window, cx: &mut Context<Self>) -> Size<Pixels> {
        let fitted = fit(self.stage.shown, window.viewport_size());
        let scale = window.scale_factor();
        let target = (fitted, scale);
        if self.fitted != Some(target) {
            let initial = self.fitted.is_none();
            self.fitted = Some(target);
            if initial {
                self.pending_resize = None;
                self.stage
                    .player
                    .update(cx, |player, _| player.resize(fitted, scale));
            } else {
                let player = self.stage.player.clone();
                self.pending_resize = Some(cx.spawn(async move |_, cx| {
                    cx.background_executor().timer(RESIZE_DEBOUNCE).await;
                    cx.update(|cx| {
                        player.update(cx, |player, _| player.resize(fitted, scale));
                    });
                }));
            }
        }
        fitted
    }
}

impl Render for VideoOverlay {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let fitted = self.fit(window, cx);
        let backdrop = overlay::backdrop("video-backdrop", cx).bg(black());
        let clip = div().id("video-content").occlude().child(WatchedClip::new(
            "video",
            self.stage.clone(),
            fitted,
            self.canvas.clone(),
        ));
        overlay::render(
            div().id("video-overlay").track_focus(&self.focus),
            backdrop,
            clip,
            cx,
        )
    }
}

fn fit(shown: Size<Pixels>, viewport: Size<Pixels>) -> Size<Pixels> {
    let scale = (viewport.width / shown.width).min(viewport.height / shown.height);
    size(shown.width * scale, shown.height * scale)
}
