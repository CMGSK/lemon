use std::rc::Rc;

use gpui_kit::*;

use super::picture::Picture;
use super::zoom_origin::ZoomOrigin;

pub type ImagePreviewHandler = Rc<dyn Fn(ImagePreview, &mut App)>;

/// A picture to open in the viewer, and where it opens from.
#[derive(Clone)]
pub struct ImagePreview {
    pub full_size_url: SharedString,
    pub animated: bool,
    /// The thumbnail, already loaded, shown while the full size loads.
    pub still: SharedString,
    /// The full image's size, or failing that the thumbnail's, which has its
    /// shape.
    pub size: Size<Pixels>,
    pub origin: ZoomOrigin,
}

/// Makes `element`, which shows `picture` with corners of `radius`, open it
/// in the viewer on click, growing from where it sits. `key` is its id.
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
