use gpui_kit::component::spinner::Spinner;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use super::clip_controls::{ClipControls, ClipFailure};
use super::play_button::{badge, centered, play_overlay};
use super::theater::Stage;
use crate::media::player::{FrameCanvas, PlayerState};
use lemon_theme::motion;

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

    pub fn still(mut self, still: SharedString) -> Self {
        self.still = Some(still);
        self
    }
}

impl RenderOnce for WatchedClip {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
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
        let hovered = window.use_keyed_state((self.id.clone(), "hovered"), cx, |_, _| false);
        let held = window.use_keyed_state((self.id.clone(), "held"), cx, |_, _| false);
        let shown = motion::ease(
            (self.id.clone(), "controls"),
            shows_controls(&state, *hovered.read(cx) || *held.read(cx)),
            motion::QUICK,
            window,
            cx,
        );
        let controls = ClipControls::new(self.stage, self.size.width, held, shown);
        let overlay = match &state {
            PlayerState::Idle | PlayerState::Ended => play_overlay(cx).into_any_element(),
            PlayerState::Loading(None) => loading().into_any_element(),
            PlayerState::Loading(Some(_)) => div()
                .absolute()
                .inset_0()
                .child(loading())
                .child(controls)
                .into_any_element(),
            PlayerState::Playing(_) | PlayerState::Paused(_) => controls.into_any_element(),
            PlayerState::Failed(_) => ClipFailure::new(page).into_any_element(),
        };
        let failed = matches!(state, PlayerState::Failed(_));
        let hover_player = player.clone();
        div()
            .id(self.id)
            .relative()
            .w(self.size.width)
            .h(self.size.height)
            .flex_none()
            .overflow_hidden()
            .bg(black())
            .on_hover(move |&entered, _, cx| {
                hovered.update(cx, |hovered, cx| {
                    *hovered = entered;
                    cx.notify();
                });
                hover_player.update(cx, |player, cx| player.set_controls_hovered(entered, cx));
            })
            .when(!failed, |this| {
                this.cursor_pointer()
                    .on_click(move |_, _, cx| player.update(cx, |player, cx| player.toggle(cx)))
            })
            .child(picture)
            .child(overlay)
    }
}

fn shows_controls(state: &PlayerState, wanted: bool) -> bool {
    match state {
        PlayerState::Playing(_) => wanted,
        PlayerState::Paused(_) | PlayerState::Loading(Some(_)) => true,
        PlayerState::Idle
        | PlayerState::Ended
        | PlayerState::Loading(None)
        | PlayerState::Failed(_) => false,
    }
}

fn loading() -> Div {
    centered(badge().child(Spinner::new().color(white())))
}

#[cfg(test)]
mod tests {
    use super::{PlayerState, shows_controls};

    #[test]
    fn controls_stay_while_paused_and_come_with_the_pointer_while_playing() {
        let playing = PlayerState::Playing(Default::default());
        assert!(!shows_controls(&playing, false));
        assert!(shows_controls(&playing, true));
        let paused = PlayerState::Paused(Default::default());
        assert!(shows_controls(&paused, false));
        assert!(!shows_controls(&PlayerState::Ended, true));
    }
}
