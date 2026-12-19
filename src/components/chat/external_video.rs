use gpui_kit::*;

use super::picture::Picture;
use super::picture_frame::PictureFrame;
use super::play_button::play_overlay;

/// A video's still that opens `url` in the browser.
#[derive(IntoElement)]
pub struct ExternalVideo {
    id: ElementId,
    still: Picture,
    url: SharedString,
}

impl ExternalVideo {
    pub fn new(id: impl Into<ElementId>, still: Picture, url: SharedString) -> Self {
        Self {
            id: id.into(),
            still,
            url,
        }
    }
}

impl RenderOnce for ExternalVideo {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        let url = self.url;
        div()
            .id(self.id)
            .relative()
            .flex_none()
            .cursor_pointer()
            .on_click(move |_, _, cx| cx.open_url(&url))
            .child(PictureFrame::new("still", self.still).radius(px(0.)))
            .child(play_overlay(cx))
    }
}
