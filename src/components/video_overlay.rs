use gpui_kit::*;

use crate::components::chat::{Stage, Theater, WatchedClip};
use crate::components::modal_overlay::{self, OverlayCloseRequested};
use crate::media_player::FrameCanvas;

/// The fullscreen clip, as large as the window lets it be at its aspect.
/// Closing it leaves the theater.
pub(super) struct VideoOverlay {
    stage: Stage,
    canvas: Entity<FrameCanvas>,
    focus: FocusHandle,
    /// The box frames were last sized for.
    fitted: Option<Size<Pixels>>,
    _player: Subscription,
    _bounds: Subscription,
}

impl EventEmitter<OverlayCloseRequested> for VideoOverlay {}

impl VideoOverlay {
    pub(super) fn new(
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
        }
    }

    /// Frames come at the size they show at, on this screen.
    fn fit(&mut self, window: &Window, cx: &mut Context<Self>) -> Size<Pixels> {
        let fitted = fit(self.stage.shown, window.viewport_size());
        if self.fitted != Some(fitted) {
            self.fitted = Some(fitted);
            let scale = window.scale_factor();
            self.stage
                .player
                .update(cx, |player, _| player.resize(fitted, scale));
        }
        fitted
    }
}

impl Render for VideoOverlay {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let fitted = self.fit(window, cx);
        let backdrop = modal_overlay::backdrop("video-backdrop", cx).bg(black());
        let clip = div().id("video-content").occlude().child(WatchedClip::new(
            "video",
            self.stage.clone(),
            fitted,
            self.canvas.clone(),
        ));
        modal_overlay::render(
            div().id("video-overlay").track_focus(&self.focus),
            backdrop,
            clip,
            cx,
        )
    }
}

/// `shown` scaled to fill `viewport` without cropping.
fn fit(shown: Size<Pixels>, viewport: Size<Pixels>) -> Size<Pixels> {
    let scale = (viewport.width / shown.width).min(viewport.height / shown.height);
    size(shown.width * scale, shown.height * scale)
}
