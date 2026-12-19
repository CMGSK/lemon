use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use super::gif_badge::gif_badge;
use super::image_preview::{ImagePreviewHandler, previewable};
use super::picture::Picture;
use crate::components::context_menu::image_menu;
use crate::design::tokens::{Radius, Tokens};

/// A picture in the box it was sized for, animating while `playing`.
#[derive(IntoElement)]
pub struct PictureFrame {
    id: ElementId,
    picture: Picture,
    playing: bool,
    radius: Option<Pixels>,
    on_preview: Option<ImagePreviewHandler>,
    message_text: Option<SharedString>,
    gif_badge: Option<bool>,
    shown_radius: Option<Pixels>,
}

impl PictureFrame {
    pub fn new(id: impl Into<ElementId>, picture: Picture) -> Self {
        Self {
            id: id.into(),
            picture,
            playing: false,
            radius: None,
            on_preview: None,
            message_text: None,
            gif_badge: None,
            shown_radius: None,
        }
    }

    pub fn playing(mut self, playing: bool) -> Self {
        self.playing = playing;
        self
    }

    pub fn radius(mut self, radius: Pixels) -> Self {
        self.radius = Some(radius);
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

    /// The corners the picture shows, when something drawn over it rounds it
    /// rather than the frame. The viewer opens from and closes into them.
    pub fn shown_radius(mut self, radius: Pixels) -> Self {
        self.shown_radius = Some(radius);
        self
    }

    /// Whether to tag the picture "GIF". Animated pictures are tagged unless
    /// told otherwise, for when whatever holds the frame tags itself.
    pub fn gif_badge(mut self, show: bool) -> Self {
        self.gif_badge = Some(show);
        self
    }
}

impl RenderOnce for PictureFrame {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let t = Tokens::get(cx);
        let (muted, well) = (t.ink_muted, t.well);
        let radius = self.radius.unwrap_or_else(|| t.radius(Radius::Card));
        let badge = self
            .gif_badge
            .unwrap_or(self.picture.animated.is_some())
            .then(|| gif_badge(cx));
        let frame = div()
            .id(self.id.clone())
            .w(self.picture.size.width)
            .h(self.picture.size.height)
            .flex_none()
            .relative()
            .overflow_hidden()
            .rounded(radius)
            .bg(well);
        let frame = previewable(
            frame,
            self.id,
            &self.picture,
            self.shown_radius.unwrap_or(radius),
            self.on_preview,
            window,
            cx,
        );
        let Picture {
            name,
            still,
            animated,
            full,
            ..
        } = self.picture;
        // `overflow_hidden` clips to a rectangle, so the image rounds itself.
        let image = move |url: SharedString| {
            img(url)
                .size_full()
                .object_fit(ObjectFit::Cover)
                .rounded(radius)
        };
        // The animation plays over the still, which shows through while it
        // loads: `img` draws nothing for its first moments.
        let playing = self.playing.then_some(animated).flatten().map(|animated| {
            image(animated)
                // `img` keeps its current frame in element state, which needs an id.
                .id("playing")
                .absolute()
                .inset_0()
        });
        let preview = still.clone();
        let original = full
            .filter(|url| !url.is_empty())
            .unwrap_or_else(|| preview.clone());
        let image_name = name.clone();
        let frame = frame
            .when(!still.is_empty(), |this| {
                this.child(image(still).id("picture").with_fallback(move || {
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
            .children(playing)
            .children(badge);
        match self.message_text {
            Some(text) => image_menu(frame, text, image_name, original, preview).into_any_element(),
            None => frame.into_any_element(),
        }
    }
}
