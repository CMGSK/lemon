use std::sync::Arc;
use std::time::Instant;

use gpui_kit::assets::IconName;
use gpui_kit::component::Icon;
use gpui_kit::component::spinner::Spinner;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use crate::components::chat::ImagePreview;
use crate::image_lru::ImageLru;
use lemon_components::image_fit::{self, Placement};
use lemon_components::modal_overlay::OverlayCloseRequested;
use lemon_theme::motion::{Shape, Zoom};
use lemon_theme::tokens::{Radius, Tokens};

const IMAGE_DRAG_THRESHOLD: f64 = 4.0;
const CLOSE_BUTTON: Pixels = px(36.);
const CLOSE_INSET: Pixels = px(16.);

/// A picture grown from its thumbnail to the middle of the window, which
/// shrinks back into it before the overlay goes.
pub(super) struct ImagePreviewOverlay {
    image: ImagePreview,
    images: Entity<ImageLru>,
    /// The picture's size: the full image's once decoded.
    natural: Size<Pixels>,
    zoomed: bool,
    pan_offset: Point<Pixels>,
    drag: Option<ImageDrag>,
    focus: FocusHandle,
    zoom: Zoom,
    last_frame: Instant,
    gone: bool,
}

struct ImageDrag {
    start_pointer: Point<Pixels>,
    start_offset: Point<Pixels>,
    moved: bool,
}

impl EventEmitter<OverlayCloseRequested> for ImagePreviewOverlay {}

impl ImagePreviewOverlay {
    pub(super) fn new(
        image: ImagePreview,
        images: Entity<ImageLru>,
        focus: FocusHandle,
        cx: &App,
    ) -> Self {
        let zoom = Zoom::open(image.origin.shape(cx), cx.reduce_motion());
        Self {
            natural: image.size,
            image,
            images,
            zoomed: false,
            pan_offset: Point::default(),
            drag: None,
            focus,
            zoom,
            last_frame: Instant::now(),
            gone: false,
        }
    }

    /// Shrinks back into the thumbnail, wherever it is now; the overlay goes
    /// once it lands.
    fn close(&mut self, cx: &mut Context<Self>) {
        if self.zoom.is_closing() {
            return;
        }
        self.drag = None;
        self.zoom
            .close(self.image.origin.shape(cx), cx.reduce_motion());
        cx.notify();
    }

    /// Magnifies about `pointer`, so the spot clicked stays under it, or
    /// fits the picture back.
    fn toggle_zoom(&mut self, pointer: Point<Pixels>, window: &Window, cx: &mut Context<Self>) {
        if self.zoom.is_closing() {
            return;
        }
        self.zoomed = !self.zoomed;
        self.pan_offset = if self.zoomed {
            image_fit::magnify_at(self.natural, window.viewport_size(), pointer)
        } else {
            Point::default()
        };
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

    fn finish_drag(&mut self, event: &MouseUpEvent, window: &mut Window, cx: &mut Context<Self>) {
        let Some(drag) = self.drag.take() else {
            return;
        };
        if !drag.moved && (event.position - drag.start_pointer).magnitude() < IMAGE_DRAG_THRESHOLD {
            self.toggle_zoom(event.position, window, cx);
        }
    }

    /// Moves the zoom on by the time since the last frame, and lets the
    /// overlay go once it has closed.
    fn step(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let now = Instant::now();
        self.zoom.advance(now - self.last_frame);
        self.last_frame = now;
        if !self.zoom.settled() {
            window.request_animation_frame();
        }
        if self.zoom.closed() && !self.gone {
            self.gone = true;
            cx.defer_in(window, |_, _, cx| cx.emit(OverlayCloseRequested));
        }
    }

    fn load(
        &self,
        url: &SharedString,
        window: &mut Window,
        cx: &mut App,
    ) -> Option<Arc<RenderImage>> {
        let resource = Resource::Uri(url.clone().into());
        self.images
            .update(cx, |cache, cx| cache.load(&resource, window, cx))
            .and_then(Result::ok)
    }
}

impl Render for ImagePreviewOverlay {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.step(window, cx);
        let decoded = if self.image.animated {
            lemon_components::animated_image::frame(
                "preview".into(),
                &self.image.full_size_url,
                window,
                cx,
            )
        } else {
            let full_size = Resource::Uri(self.image.full_size_url.clone().into());
            self.images
                .update(cx, |cache, cx| cache.load(&full_size, window, cx))
        };
        let still = if self.image.still == self.image.full_size_url {
            None
        } else {
            self.load(&self.image.still, window, cx)
        };
        let failed = matches!(decoded, Some(Err(_))) && still.is_none();
        self.natural = match &decoded {
            Some(Ok(decoded)) => decoded.size(0).map(|side| px(side.0 as f32)),
            _ => self.image.size,
        };
        let Placement {
            bounds,
            pan,
            pan_limit,
        } = image_fit::place(
            self.natural,
            window.viewport_size(),
            self.zoomed,
            self.pan_offset,
        );
        let t = Tokens::get(cx);
        let pose = self.zoom.pose(Shape {
            bounds,
            radius: t.radius(Radius::Sheet),
        });
        let (shape, radius) = (pose.shape.bounds, pose.shape.radius);
        let open = !self.zoom.is_closing();

        let mut backdrop = div()
            .id("image-backdrop")
            .absolute()
            .inset_0()
            .bg(rgba(0x000000cc))
            .opacity(pose.dim)
            .occlude()
            .on_click(cx.listener(|this, _, _, cx| this.close(cx)));

        // An `img` with no size of its own takes the image's pixel size, so a
        // big screenshot would spill out of the box; `size_full` holds it in.
        let picture = |source: Arc<RenderImage>| {
            img(source)
                .absolute()
                .inset_0()
                .size_full()
                .object_fit(ObjectFit::Contain)
                .rounded(radius)
        };
        let full = match decoded {
            Some(Ok(decoded)) => Some(picture(decoded).id("preview-image")),
            _ => None,
        };
        let loading = full.is_none() && !failed && open;
        let mut content = div()
            .id("image-preview-content")
            .absolute()
            .left(shape.origin.x)
            .top(shape.origin.y)
            .w(shape.size.width)
            .h(shape.size.height)
            .occlude()
            .opacity(pose.opacity)
            // The thumbnail shows while the full size loads, and stays
            // under it: `img` draws nothing for its first moments.
            .children(still.map(|still| picture(still).id("preview-still")))
            .children(full)
            .when(loading, |this| {
                this.child(
                    div()
                        .absolute()
                        .inset_0()
                        .flex()
                        .items_center()
                        .justify_center()
                        .child(Spinner::new()),
                )
            });
        if open && !failed {
            content = content.cursor_pointer();
            if pan_limit == Point::default() {
                content = content.on_click(cx.listener(|this, event: &ClickEvent, window, cx| {
                    this.toggle_zoom(event.position(), window, cx)
                }));
            } else {
                let follow =
                    || cx.listener(move |this, event, _, cx| this.pan(event, pan_limit, cx));
                // Keep panning if the pointer moves off the image onto the backdrop.
                backdrop = backdrop.on_mouse_move(follow());
                content = content
                    .on_mouse_move(follow())
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(move |this, event: &MouseDownEvent, _, _| {
                            this.drag = Some(ImageDrag {
                                start_pointer: event.position,
                                start_offset: pan,
                                moved: false,
                            });
                        }),
                    )
                    .on_mouse_up(MouseButton::Left, cx.listener(Self::finish_drag))
                    .on_mouse_up_out(
                        MouseButton::Left,
                        cx.listener(|this, _, _, _| this.drag = None),
                    );
            }
        }

        let error = failed.then(|| {
            div()
                .absolute()
                .inset_0()
                .flex()
                .items_center()
                .justify_center()
                .opacity(pose.dim)
                .child(
                    lemon_theme::surface::raised(cx)
                        .p_4()
                        .text_color(t.ink)
                        .occlude()
                        .child("Couldn't load this image."),
                )
        });

        let close = div()
            .id("image-preview-close")
            .absolute()
            .top(CLOSE_INSET)
            .right(CLOSE_INSET)
            .size(CLOSE_BUTTON)
            .flex()
            .items_center()
            .justify_center()
            .rounded_full()
            .bg(white().opacity(0.12))
            .hover(|s| s.bg(white().opacity(0.2)))
            .text_color(white())
            .cursor_pointer()
            .opacity(pose.dim)
            .occlude()
            .child(Icon::new(IconName::Close).size(px(18.)))
            .on_click(cx.listener(|this, _, _, cx| this.close(cx)));

        deferred(
            div()
                .id("image-preview")
                .track_focus(&self.focus)
                .absolute()
                .inset_0()
                .on_key_down(cx.listener(|this, event: &KeyDownEvent, _, cx| {
                    if event.keystroke.key == "escape" {
                        cx.stop_propagation();
                        this.close(cx);
                    }
                }))
                .child(backdrop)
                .when(!failed, |this| this.child(content))
                .children(error)
                .child(close),
        )
        .with_priority(1)
    }
}
