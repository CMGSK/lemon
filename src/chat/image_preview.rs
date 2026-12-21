use std::rc::Rc;

use gpui_kit::*;

use super::picture::Picture;
use super::zoom_origin::ZoomOrigin;

pub type ImagePreviewHandler = Rc<dyn Fn(ImagePreview, &mut App)>;

#[derive(Clone)]
pub struct ImagePreview {
    pub full_size_url: SharedString,
    pub animated: bool,
    pub still: SharedString,
    pub size: Size<Pixels>,
    pub origin: ZoomOrigin,
}

pub fn previewable(
    element: Stateful<Div>,
    key: ElementId,
    picture: &Picture,
    radius: Pixels,
    on_preview: Option<ImagePreviewHandler>,
    window: &mut Window,
    cx: &mut App,
) -> Stateful<Div> {
    let full = picture.full.clone().filter(|url| !url.is_empty());
    let Some((full_size_url, on_preview)) = full.zip(on_preview) else {
        return element;
    };
    let (origin, mark) = ZoomOrigin::track(key, radius, window, cx);
    let preview = ImagePreview {
        full_size_url,
        animated: picture.animated,
        still: picture.thumbnail(window.scale_factor(), false),
        size: picture.natural.unwrap_or(picture.size),
        origin,
    };
    element
        .relative()
        .cursor_pointer()
        .child(mark)
        .on_click(move |_, _, cx| on_preview(preview.clone(), cx))
}
