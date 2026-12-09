use std::rc::Rc;

use gpui_kit::component::ActiveTheme as _;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use super::picture::Picture;
use crate::animation::Animation;

pub type ImagePreviewHandler = Rc<dyn Fn(ImagePreview, &mut App)>;

#[derive(Clone)]
pub struct ImagePreview {
    pub full_size_url: SharedString,
    pub animated: bool,
}

/// A picture in the box it was sized for, animating while `playing`.
#[derive(IntoElement)]
pub struct PictureFrame {
    id: ElementId,
    picture: Picture,
    playing: bool,
    radius: Pixels,
    on_preview: Option<ImagePreviewHandler>,
}

impl PictureFrame {
    pub fn new(id: impl Into<ElementId>, picture: Picture) -> Self {
        Self {
            id: id.into(),
            picture,
            playing: false,
            radius: px(6.),
            on_preview: None,
        }
    }

    pub fn playing(mut self, playing: bool) -> Self {
        self.playing = playing;
        self
    }

    pub fn radius(mut self, radius: Pixels) -> Self {
        self.radius = radius;
        self
    }

    pub fn on_preview(mut self, handler: Option<ImagePreviewHandler>) -> Self {
        self.on_preview = handler;
        self
    }
}

impl RenderOnce for PictureFrame {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let scale = window.scale_factor();
        let still = self.picture.still(scale);
        let animated = self.picture.animated(scale);
        let Picture {
            name, size, full, ..
        } = self.picture;
        let muted = cx.theme().muted_foreground;
        let frame = move |url: SharedString| img(url).size_full().object_fit(ObjectFit::Cover);
        let is_animated = animated.is_some();
        let fallback = move || {
            div()
                .size_full()
                .flex()
                .items_center()
                .justify_center()
                .p_2()
                .text_xs()
                .text_color(muted)
                .child(name.clone())
        };
        let mut picture = None;
        if let Some(url) = animated {
            let direct = still.as_ref() == Some(&url);
            let first_only = !self.playing || cx.reduce_motion();
            if direct || !first_only {
                let animation = Animation::for_url(self.id.clone(), url, first_only, window, cx);
                if animation.read(cx).size().is_some() {
                    picture = Some(animation.into_any_element());
                } else if direct {
                    picture = Some(if animation.read(cx).failed() {
                        fallback().into_any_element()
                    } else {
                        Empty.into_any_element()
                    });
                }
            }
        }
        let picture = picture.or_else(|| {
            still.map(|still| {
                frame(still)
                    .id("picture")
                    .with_fallback(move || fallback().into_any_element())
                    .into_any_element()
            })
        });
        div()
            .id(self.id)
            .w(size.width)
            .h(size.height)
            .flex_none()
            .overflow_hidden()
            .rounded(self.radius)
            .bg(cx.theme().muted)
            .when_some(
                full.zip(self.on_preview),
                |this, (full_size_url, on_preview)| {
                    let preview = ImagePreview {
                        full_size_url,
                        animated: is_animated,
                    };
                    this.cursor_pointer().on_click(move |_, _, cx| {
                        on_preview(preview.clone(), cx);
                    })
                },
            )
            .children(picture)
    }
}
