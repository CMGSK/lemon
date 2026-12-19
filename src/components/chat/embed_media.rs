use gpui_kit::component::h_flex;
use gpui_kit::*;

use super::clip_frame::ClipFrame;
use super::embed::CardMedia;
use super::external_video::ExternalVideo;
use super::image_preview::ImagePreviewHandler;
use super::picture_frame::PictureFrame;
use crate::components::context_menu::MessageActions;
use crate::design::tokens::{Radius, Tokens};

/// Matches the 2px the gallery cells leave between them.
const GAP: Pixels = px(2.);

/// A card's picture, video or gallery, inset in the card with rounded
/// corners.
#[derive(IntoElement)]
pub struct EmbedMedia {
    pub media: CardMedia,
    pub playing: bool,
    pub on_preview: Option<ImagePreviewHandler>,
    pub actions: MessageActions,
}

impl RenderOnce for EmbedMedia {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        let t = Tokens::get(cx);
        let rounded = t.radius(Radius::Control);
        let frame = |id: ElementId, picture| {
            PictureFrame::new(id, picture)
                .radius(px(0.))
                .playing(self.playing)
                .shown_radius(rounded)
                .on_preview(self.on_preview.clone())
                .with_message_menu(self.actions.clone())
        };
        let content = match self.media {
            CardMedia::Picture(picture) => frame("media".into(), picture).into_any_element(),
            CardMedia::Gallery(pictures) => h_flex()
                .flex_wrap()
                .gap(GAP)
                .children(
                    pictures
                        .into_iter()
                        .enumerate()
                        .map(|(index, picture)| frame(("gallery", index).into(), picture)),
                )
                .into_any_element(),
            CardMedia::Clip(clip) => ClipFrame::new("clip", clip)
                .playing(self.playing)
                .shown_radius(rounded)
                .on_preview(self.on_preview.clone())
                .into_any_element(),
            CardMedia::External { still, url } => {
                ExternalVideo::new("video", still, url).into_any_element()
            }
        };
        div()
            .relative()
            .flex_none()
            .overflow_hidden()
            .child(content)
            .child(corners(rounded, t.bar()))
    }
}

/// Rounds whatever sits under it, by covering its corners in the card's
/// `color`. A video frame is a texture that can't round itself, so a gallery,
/// a still and the video playing over it are rounded the same way.
///
/// It is a ring whose inner edge is the media's rounded outline. It has to
/// reach the media's square corner, `radius * (√2 - 1)` beyond the curve. The
/// media clips it, so only the corners get painted and the translucent card
/// around the media is not painted twice.
fn corners(radius: Pixels, color: Hsla) -> Div {
    let ring = radius * 0.5 + px(1.);
    div()
        .absolute()
        .top(-ring)
        .left(-ring)
        .right(-ring)
        .bottom(-ring)
        .rounded(radius + ring)
        .border(ring)
        .border_color(color)
}
