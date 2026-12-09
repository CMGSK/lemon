use gpui_kit::component::spinner::Spinner;
use gpui_kit::*;

use crate::animation::Animation;
use crate::components::chat::ImagePreview;
use crate::components::modal_overlay::{self, OverlayCloseRequested};
use crate::image_lru::ImageLru;

const IMAGE_DRAG_THRESHOLD: f64 = 4.0;

pub(super) struct ImagePreviewOverlay {
    image: ImagePreview,
    images: Entity<ImageLru>,
    zoomed: bool,
    pan_offset: Point<Pixels>,
    drag: Option<ImageDrag>,
    focus: FocusHandle,
}

struct ImageDrag {
    start_pointer: Point<Pixels>,
    start_offset: Point<Pixels>,
    moved: bool,
}

impl EventEmitter<OverlayCloseRequested> for ImagePreviewOverlay {}

impl ImagePreviewOverlay {
    pub(super) fn new(image: ImagePreview, images: Entity<ImageLru>, focus: FocusHandle) -> Self {
        Self {
            image,
            images,
            zoomed: false,
            pan_offset: Point::default(),
            drag: None,
            focus,
        }
    }

    fn toggle_zoom(&mut self, cx: &mut Context<Self>) {
        self.zoomed = !self.zoomed;
        self.pan_offset = Point::default();
        self.drag = None;
        cx.notify();
    }

    fn pan(&mut self, event: &MouseMoveEvent, pan_limit: Point<Pixels>, cx: &mut Context<Self>) {
        if !event.dragging() {
            self.drag = None;
            return;
        }
        let Some(drag) = &mut self.drag else {
            return;
        };
        let delta = event.position - drag.start_pointer;
        drag.moved |= delta.magnitude() >= IMAGE_DRAG_THRESHOLD;
        if !drag.moved {
            return;
        }

        let offset = (drag.start_offset + delta).clamp(&pan_limit.map(|axis| -axis), &pan_limit);
        if offset != self.pan_offset {
            self.pan_offset = offset;
            cx.notify();
        }
    }

    fn finish_drag(&mut self, event: &MouseUpEvent, _: &mut Window, cx: &mut Context<Self>) {
        let Some(drag) = self.drag.take() else {
            return;
        };
        if !drag.moved && (event.position - drag.start_pointer).magnitude() < IMAGE_DRAG_THRESHOLD {
            self.toggle_zoom(cx);
        }
    }
}

impl Render for ImagePreviewOverlay {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let decoded = if self.image.animated {
            let animation = Animation::for_url(
                "full-animation".into(),
                self.image.full_size_url.clone(),
                cx.reduce_motion(),
                window,
                cx,
            );
            let player = animation.read(cx);
            if player.failed() {
                Some(Err(()))
            } else {
                player
                    .size()
                    .map(|size| Ok((size, animation.into_any_element())))
            }
        } else {
            let full_size = Resource::Uri(self.image.full_size_url.clone().into());
            self.images
                .update(cx, |cache, cx| cache.load(&full_size, window, cx))
                .map(|result| {
                    result
                        .map(|image| {
                            (
                                image.size(0),
                                img(image)
                                    .id("preview-image")
                                    .size_full()
                                    .into_any_element(),
                            )
                        })
                        .map_err(|_| ())
                })
        };
        let mut backdrop = modal_overlay::backdrop("image-backdrop", cx);
        // avoid triggering backdrop effect when clicking the image
        let content = div().id("image-preview-content").flex_none().occlude();
        let content = match decoded {
            Some(Ok((size, image))) => {
                let natural = size.map(|side| px(side.0 as f32));
                let viewport = window.viewport_size();
                let fit_scale = (viewport.width * 0.7 / natural.width)
                    .min(viewport.height * 0.7 / natural.height)
                    .min(1.0);
                let scale = if self.zoomed {
                    fit_scale * 2.5
                } else {
                    fit_scale
                };
                let width = natural.width * scale;
                let height = natural.height * scale;
                let pan_limit = point(
                    (width - viewport.width).max(px(0.0)) * 0.5,
                    (height - viewport.height).max(px(0.0)) * 0.5,
                );
                let offset = self
                    .pan_offset
                    .clamp(&pan_limit.map(|axis| -axis), &pan_limit);
                let content = content
                    .relative()
                    .left(offset.x)
                    .top(offset.y)
                    .w(width)
                    .h(height)
                    .cursor_pointer()
                    .child(image);

                if pan_limit == Point::default() {
                    content.on_click(cx.listener(|this, _, _, cx| this.toggle_zoom(cx)))
                } else {
                    let pan =
                        || cx.listener(move |this, event, _, cx| this.pan(event, pan_limit, cx));
                    // Keep panning if the pointer moves off the image onto the backdrop.
                    backdrop = backdrop.on_mouse_move(pan());
                    content
                        .on_mouse_move(pan())
                        .on_mouse_down(
                            MouseButton::Left,
                            cx.listener(move |this, event: &MouseDownEvent, _, _| {
                                this.drag = Some(ImageDrag {
                                    start_pointer: event.position,
                                    start_offset: offset,
                                    moved: false,
                                });
                            }),
                        )
                        .on_mouse_up(MouseButton::Left, cx.listener(Self::finish_drag))
                        .on_mouse_up_out(
                            MouseButton::Left,
                            cx.listener(|this, _, _, _| this.drag = None),
                        )
                }
            }
            Some(Err(_)) => content
                .rounded_md()
                .bg(rgb(0x202020))
                .p_4()
                .child("Couldn't load this image."),
            None => content.child(Spinner::new()),
        };

        modal_overlay::render(
            div()
                .id("image-preview")
                .track_focus(&self.focus)
                .text_color(white()),
            backdrop,
            content,
            cx,
        )
    }
}
