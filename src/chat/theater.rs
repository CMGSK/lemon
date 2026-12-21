use gpui_kit::*;

use crate::media::player::MediaPlayer;

#[derive(Clone)]
pub struct Stage {
    pub player: Entity<MediaPlayer>,
    pub page: Option<SharedString>,
    pub shown: Size<Pixels>,
}

#[derive(Default)]
pub struct Theater(Option<Stage>);

impl Global for Theater {}

impl Theater {
    pub fn stage(cx: &App) -> Option<&Stage> {
        cx.try_global::<Self>()
            .and_then(|theater| theater.0.as_ref())
    }

    pub fn enter(stage: Stage, cx: &mut App) {
        cx.set_global(Self(Some(stage)));
    }

    pub fn leave(cx: &mut App) {
        if Self::stage(cx).is_some() {
            cx.set_global(Self(None));
        }
    }
}
