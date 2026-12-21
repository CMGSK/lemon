use gpui_kit::*;

use crate::media::player::MediaPlayer;

/// A watched clip, with what its controls and a fullscreen view need.
#[derive(Clone)]
pub struct Stage {
    pub player: Entity<MediaPlayer>,
    /// Where the clip lives on the web.
    pub page: Option<SharedString>,
    /// The box it shows in inline, which also gives its aspect.
    pub shown: Size<Pixels>,
}

/// The clip watched fullscreen, if any. The main view shows it above
/// everything while it is set.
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
