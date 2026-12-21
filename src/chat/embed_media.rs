use gpui_kit::component::h_flex;
use gpui_kit::*;

use super::clip_frame::ClipFrame;
use super::embed::CardMedia;
use super::external_video::ExternalVideo;
use super::image_preview::ImagePreviewHandler;
use super::picture_frame::PictureFrame;
use crate::context_menu::MessageActions;
use lemon_theme::tokens::{Radius, Tokens};

const GAP: Pixels = px(2.);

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
                .bare()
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
            .child(
                div()
                    .absolute()
                    .inset_0()
                    .rounded(rounded)
                    .shadow(vec![t.photo_edge()]),
            )
    }
}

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
