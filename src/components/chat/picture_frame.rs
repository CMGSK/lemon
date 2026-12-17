use std::rc::Rc;

use gpui_kit::component::ActiveTheme as _;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use super::picture::Picture;
use crate::components::context_menu::image_menu;
use crate::design::tokens::Tokens;

pub type ImagePreviewHandler = Rc<dyn Fn(ImagePreview, &mut App)>;

#[derive(Clone)]
pub struct ImagePreview {
    pub full_size_url: SharedString,
}

/// A picture in the box it was sized for, animating while `playing`.
#[derive(IntoElement)]
pub struct PictureFrame {
    id: ElementId,
    picture: Picture,
    playing: bool,
    radius: Pixels,
    on_preview: Option<ImagePreviewHandler>,
    message_text: Option<SharedString>,
}

impl PictureFrame {
    pub fn new(id: impl Into<ElementId>, picture: Picture) -> Self {
        Self {
            id: id.into(),
            picture,
            playing: false,
            radius: px(12.),
            on_preview: None,
            message_text: None,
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

    pub fn with_message_menu(mut self, message_text: SharedString) -> Self {
        self.message_text = Some(message_text);
        self
    }
}

impl RenderOnce for PictureFrame {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        let Picture {
            name,
            still,
            animated,
            size,
            full,
        } = self.picture;
        let muted = cx.theme().muted_foreground;
        let radius = if Tokens::get(cx).look.rounded_edges {
            self.radius
        } else {
            px(0.)
        };
        // `overflow_hidden` clips to a rectangle, so the image rounds itself.
        let frame = move |url: SharedString| {
            img(url)
                .size_full()
                .object_fit(ObjectFit::Cover)
                .rounded(radius)
        };
        // The animation plays over the still, which shows through while it
        // loads: `img` draws nothing for its first moments.
        let playing = self.playing.then_some(animated).flatten().map(|animated| {
            frame(animated)
                // `img` keeps its current frame in element state, which needs an id.
                .id("playing")
                .absolute()
                .inset_0()
        });
        let preview = still.clone();
        let original = full
            .clone()
            .filter(|url| !url.is_empty())
            .unwrap_or_else(|| preview.clone());
        let image_name = name.clone();
        let frame = div()
            .id(self.id)
            .w(size.width)
            .h(size.height)
            .flex_none()
            .relative()
            .overflow_hidden()
            .rounded(radius)
            .bg(cx.theme().muted)
            .when_some(
                full.zip(self.on_preview),
                |this, (full_size_url, on_preview)| {
                    let preview = ImagePreview { full_size_url };
                    this.cursor_pointer().on_click(move |_, _, cx| {
                        on_preview(preview.clone(), cx);
                    })
                },
            )
            .when(!still.is_empty(), |this| {
                this.child(frame(still).id("picture").with_fallback(move || {
                    div()
                        .size_full()
                        .flex()
                        .items_center()
                        .justify_center()
                        .p_2()
                        .text_xs()
                        .text_color(muted)
                        .child(name.clone())
                        .into_any_element()
                }))
            })
            .children(playing);
        match self.message_text {
            Some(text) => image_menu(frame, text, image_name, original, preview).into_any_element(),
            None => frame.into_any_element(),
        }
    }
}
