use std::sync::Arc;

use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use super::clip::{Clip, Playback};
use super::external_video::ExternalVideo;
use super::picture::Picture;
use super::picture_frame::PictureFrame;
use super::theater::{Stage, Theater};
use super::watched_clip::WatchedClip;
use crate::media_player::{self, MediaPlayer, PlayerState};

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
        let player = window.use_keyed_state(key, cx, |_, cx| {
            MediaPlayer::new(&url, mode, shown, scale, cx)
        });
        if !Theater::stage(cx).is_some_and(|stage| stage.player == player) {
            player.update(cx, |player, _| player.resize(shown, scale));
        }
        match mode {
            Playback::Loop => {
                player.update(cx, |player, cx| player.follow(self.playing, cx));
                looping(self.id, &player, still, self.playing, cx)
            }
            Playback::Watch => {
                let stage = Stage {
                    player,
                    page,
                    shown,
                };
                WatchedClip::new(self.id, stage, shown)
                    .when_some(still.still(scale), |clip, still| clip.still(still))
                    .into_any_element()
            }
        }
    }
}

/// Frames once they come, the still until then, and the animated still if
/// the clip cannot play.
fn looping(
    id: ElementId,
    player: &Entity<MediaPlayer>,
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
            .child(media_player::frame(player.clone()).size_full())
            .into_any_element(),
        false => PictureFrame::new(id, still)
            .radius(px(0.))
            .playing(playing && failed)
            .into_any_element(),
    }
}
