use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use super::gif_badge::gif_badge;
use super::image_preview::{ImagePreviewHandler, previewable};
use super::picture::Picture;
use crate::context_menu::{MessageActions, image_menu};
use crate::media::image_lru::is_loaded;
use lemon_components::picture;
use lemon_theme::motion;
use lemon_theme::tokens::{Radius, TextSize, Tokens};

#[derive(IntoElement)]
pub struct PictureFrame {
    id: ElementId,
    picture: Picture,
    playing: bool,
    radius: Option<Pixels>,
    on_preview: Option<ImagePreviewHandler>,
    actions: Option<MessageActions>,
    gif_badge: Option<bool>,
    shown_radius: Option<Pixels>,
    bare: bool,
}

impl PictureFrame {
    pub fn new(id: impl Into<ElementId>, picture: Picture) -> Self {
        Self {
            id: id.into(),
            picture,
            playing: false,
            radius: None,
            on_preview: None,
            actions: None,
            gif_badge: None,
            shown_radius: None,
            bare: false,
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

    pub fn bare(mut self) -> Self {
        self.bare = true;
        self.radius(px(0.))
    }

    pub fn on_preview(mut self, handler: Option<ImagePreviewHandler>) -> Self {
        self.on_preview = handler;
        self
    }

    pub fn with_message_menu(mut self, actions: MessageActions) -> Self {
        self.actions = Some(actions);
        self
    }

    pub fn shown_radius(mut self, radius: Pixels) -> Self {
        self.shown_radius = Some(radius);
        self
    }

    pub fn gif_badge(mut self, show: bool) -> Self {
        self.gif_badge = Some(show);
        self
    }
}

impl RenderOnce for PictureFrame {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let t = Tokens::get(cx);
        let (muted, well) = (t.ink_muted, t.well);
        let edge = (!self.bare).then(|| t.photo_edge());
        let radius = self.radius.unwrap_or_else(|| t.radius(Radius::Card));
        let badge = self
            .gif_badge
            .unwrap_or(self.picture.animated)
            .then(gif_badge);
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
            self.id.clone(),
            &self.picture,
            self.shown_radius.unwrap_or(radius),
            self.on_preview,
            window,
            cx,
        );
        let still = self.picture.thumbnail(window.scale_factor(), false);
        let thumbnail: Option<ImageSource> =
            if self.picture.animated && self.picture.request.is_none() {
                let key = (self.id.clone(), "still").into();
                picture::still(key, &still, window, cx)
                    .and_then(Result::ok)
                    .map(Into::into)
            } else {
                (!still.is_empty()).then(|| still.clone().into())
            };
        let loaded = thumbnail
            .as_ref()
            .is_some_and(|source| is_loaded(source, window, cx));
        let shown = motion::ease(
            (self.id.clone(), "loaded"),
            loaded,
            motion::STANDARD,
            window,
            cx,
        );
        let animated = (self.playing && self.picture.animated)
            .then(|| self.picture.thumbnail(window.scale_factor(), true));
        let Picture { name, full, .. } = self.picture;
        let image = move |source: ImageSource| {
            img(source)
                .size_full()
                .object_fit(ObjectFit::Cover)
                .rounded(radius)
        };
        let playing = animated
            .and_then(|url| picture::frame(self.id, &url, window, cx)?.ok())
            .map(|frame| image(frame.into()).id("playing").absolute().inset_0());
        let preview = still.clone();
        let original = full
            .filter(|url| !url.is_empty())
            .unwrap_or_else(|| preview.clone());
        let image_name = name.clone();
        let frame =
            frame
                .when_some(thumbnail, |this, thumbnail| {
                    this.child(image(thumbnail).id("picture").opacity(shown).with_fallback(
                        move || {
                            div()
                                .size_full()
                                .flex()
                                .items_center()
                                .justify_center()
                                .p_2()
                                .text_size(TextSize::Caption)
                                .text_color(muted)
                                .child(name.clone())
                                .into_any_element()
                        },
                    ))
                })
                .children(playing)
                .children(edge.map(|edge| {
                    div()
                        .absolute()
                        .inset_0()
                        .rounded(radius)
                        .shadow(vec![edge])
                }))
                .children(badge);
        match self.actions {
            Some(actions) => {
                image_menu(frame, actions, image_name, original, preview).into_any_element()
            }
            None => frame.into_any_element(),
        }
    }
}
