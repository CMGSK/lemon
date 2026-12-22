use gpui_kit::*;

use super::MainView;
use crate::chat::{Stage, Theater};
use crate::media::video_overlay::VideoOverlay;

pub(super) struct Screening {
    pub(super) stage: Stage,
    pub(super) made_fullscreen: bool,
}

impl MainView {
    pub(super) fn theater_changed(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let stage = Theater::stage(cx).cloned();
        let showing = self
            .screening
            .as_ref()
            .map(|screening| &screening.stage.player);
        if stage.as_ref().map(|stage| &stage.player) == showing {
            return;
        }
        if let Some(screening) = self.screening.take() {
            self.close_overlay(window, cx);
            if screening.made_fullscreen && window.is_fullscreen() {
                window.toggle_fullscreen();
            }
            let shown = screening.stage.shown;
            screening
                .stage
                .player
                .update(cx, |player, _| player.resize(shown, window.scale_factor()));
        }
        let Some(stage) = stage else {
            return;
        };
        if self.overlay.is_some() {
            Theater::leave(cx);
            return;
        }
        let made_fullscreen = !window.is_fullscreen();
        if made_fullscreen {
            window.toggle_fullscreen();
        }
        let shown = stage.clone();
        self.show_overlay(window, cx, |focus, window, cx| {
            VideoOverlay::new(shown, focus, window, cx)
        });
        self.screening = Some(Screening {
            stage,
            made_fullscreen,
        });
    }
}
