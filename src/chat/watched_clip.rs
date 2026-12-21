use gpui_kit::component::spinner::Spinner;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use super::clip_controls::{ClipControls, ClipFailure};
use super::play_button::{badge, centered, play_overlay};
use super::theater::Stage;
use crate::media::player::{FrameCanvas, PlayerState};

const GROUP: &str = "clip";

/// A clip the viewer starts, with its controls, in a box of `size`: its
/// frames once they come, the still until then. A click plays or pauses.
#[derive(IntoElement)]
pub struct WatchedClip {
    id: ElementId,
    stage: Stage,
    size: Size<Pixels>,
    canvas: Entity<FrameCanvas>,
    still: Option<SharedString>,
}

impl WatchedClip {
    pub fn new(
        id: impl Into<ElementId>,
        stage: Stage,
        size: Size<Pixels>,
        canvas: Entity<FrameCanvas>,
    ) -> Self {
        Self {
            id: id.into(),
            stage,
            size,
            canvas,
            still: None,
        }
    }

    /// Shown until the first frame.
    pub fn still(mut self, still: SharedString) -> Self {
        self.still = Some(still);
        self
    }
}

impl RenderOnce for WatchedClip {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        let player = self.stage.player.clone();
        let (state, has_frame) = {
            let player = player.read(cx);
            (player.state().clone(), player.has_frame())
        };
        let picture = match (has_frame, self.still) {
            (true, _) => self.canvas.into_any_element(),
            (false, Some(still)) => img(still)
                .size_full()
                .object_fit(ObjectFit::Cover)
                .with_fallback(|| div().size_full().bg(black()).into_any_element())
                .into_any_element(),
            (false, None) => div().into_any_element(),
        };
        let page = self.stage.page.clone();
        let controls = ClipControls::new(self.stage, self.size.width);
        let overlay = match &state {
            PlayerState::Idle | PlayerState::Ended => play_overlay(cx).into_any_element(),
            PlayerState::Loading(None) => loading().into_any_element(),
            // A refill mid-play keeps the controls, so a drag along them goes on.
            PlayerState::Loading(Some(_)) => div()
                .absolute()
                .inset_0()
                .child(loading())
                .child(controls)
                .into_any_element(),
            PlayerState::Playing(_) => controls.on_hover_of(GROUP).into_any_element(),
            PlayerState::Paused(_) => controls.into_any_element(),
            PlayerState::Failed(_) => ClipFailure::new(page).into_any_element(),
        };
        let failed = matches!(state, PlayerState::Failed(_));
        let hover_player = player.clone();
        div()
            .id(self.id)
            .group(GROUP)
            .relative()
            .w(self.size.width)
            .h(self.size.height)
            .flex_none()
            .overflow_hidden()
            .bg(black())
            .on_hover(move |&hovered, _, cx| {
                hover_player.update(cx, |player, cx| player.set_controls_hovered(hovered, cx));
            })
            .when(!failed, |this| {
                this.cursor_pointer()
                    .on_click(move |_, _, cx| player.update(cx, |player, cx| player.toggle(cx)))
            })
            .child(picture)
            .child(overlay)
    }
}

fn loading() -> Div {
    centered(badge().child(Spinner::new().color(white())))
}
