use std::time::Duration;

use gpui_kit::*;

use crate::components::chat::{Stage, Theater, WatchedClip};
use crate::components::modal_overlay::{self, OverlayCloseRequested};
use crate::media_player::FrameCanvas;

/// Debounce window before re-negotiating GStreamer scaling caps during an
/// interactive window resize drag. GPUI scales the live frame on the GPU in
/// the meantime, then snaps to native sharpness once the drag settles.
const RESIZE_DEBOUNCE: Duration = Duration::from_millis(80);

/// The fullscreen clip, as large as the window lets it be at its aspect.
/// Closing it leaves the theater.
pub(super) struct VideoOverlay {
    stage: Stage,
    canvas: Entity<FrameCanvas>,
    focus: FocusHandle,
    /// The `(box, scale)` last requested or scheduled for the media pipeline.
    fitted: Option<(Size<Pixels>, f32)>,
    pending_resize: Option<Task<()>>,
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
            pending_resize: None,
        }
    }

    /// Frames come at the size they show at, on this screen. The initial open
    /// sizes the pipeline immediately; interactive window resizes debounce so
    /// dragging the border doesn't thrash GStreamer caps every frame.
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
