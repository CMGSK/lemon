use gpui_kit::component::h_flex;
use gpui_kit::*;

use super::clip_frame::ClipFrame;
use super::embed::CardMedia;
use super::external_video::ExternalVideo;
use super::picture_frame::{ImagePreviewHandler, PictureFrame};

/// Matches the 2px the gallery cells leave between them.
const GAP: Pixels = px(2.);

/// A card's picture, video still or gallery, run edge to edge, under a
/// hairline of `border` that parts it from the text above.
#[derive(IntoElement)]
pub struct EmbedMedia {
    pub media: CardMedia,
    pub playing: bool,
    pub on_preview: Option<ImagePreviewHandler>,
    pub message_text: SharedString,
    pub border: Hsla,
}

impl RenderOnce for EmbedMedia {
    fn render(self, _: &mut Window, _: &mut App) -> impl IntoElement {
        let frame = |id: ElementId, picture| {
            PictureFrame::new(id, picture)
                .radius(px(0.))
                .playing(self.playing)
                .on_preview(self.on_preview.clone())
                .with_message_menu(self.message_text.clone())
        };
        let content = match self.media {
            CardMedia::Picture(picture) => frame("media".into(), picture).into_any_element(),
            CardMedia::Gallery(pictures) => h_flex()
                .w_full()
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
                .into_any_element(),
            CardMedia::External { still, url } => {
                ExternalVideo::new("video", still, url).into_any_element()
            }
        };
        h_flex()
            .w_full()
            .justify_center()
            .bg(black().opacity(0.12))
            .border_t_1()
            .border_color(self.border)
            .child(content)
    }
}
