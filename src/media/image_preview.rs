use std::sync::Arc;
use std::time::Instant;

use gpui_kit::assets::IconName;
use gpui_kit::component::Icon;
use gpui_kit::component::spinner::Spinner;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use crate::chat::ImagePreview;
use crate::media::image_lru::ImageLru;
use lemon_components::overlay::OverlayCloseRequested;
use lemon_components::picture::{self, Placement};
use lemon_theme::motion::{self, Ramp, Shape, Zoom};
use lemon_theme::tokens::{Radius, Tokens};

const IMAGE_DRAG_THRESHOLD: f64 = 4.0;
const CLOSE_BUTTON: Pixels = px(36.);
const CLOSE_INSET: Pixels = px(16.);

pub(crate) struct ImagePreviewOverlay {
    image: ImagePreview,
    images: Entity<ImageLru>,
    natural: Size<Pixels>,
    resize: Option<(Size<Pixels>, Ramp)>,
    zoomed: bool,
    pan_offset: Point<Pixels>,
    drag: Option<ImageDrag>,
    focus: FocusHandle,
    zoom: Zoom,
    last_frame: Option<Instant>,
    gone: bool,
}

struct ImageDrag {
    start_pointer: Point<Pixels>,
    start_offset: Point<Pixels>,
    moved: bool,
}

impl EventEmitter<OverlayCloseRequested> for ImagePreviewOverlay {}

impl ImagePreviewOverlay {
    pub(crate) fn new(
        image: ImagePreview,
        images: Entity<ImageLru>,
        focus: FocusHandle,
        cx: &App,
    ) -> Self {
        let zoom = Zoom::open(image.origin.shape(cx), cx.reduce_motion());
        Self {
            natural: image.size,
            resize: None,
            image,
            images,
            zoomed: false,
            pan_offset: Point::default(),
            drag: None,
            focus,
            zoom,
            last_frame: None,
            gone: false,
        }
    }

    fn close(&mut self, cx: &mut Context<Self>) {
        if self.zoom.is_closing() {
            return;
        }
        self.drag = None;
        self.zoom
            .close(self.image.origin.shape(cx), cx.reduce_motion());
        cx.notify();
    }

    fn toggle_zoom(&mut self, pointer: Point<Pixels>, window: &Window, cx: &mut Context<Self>) {
        if self.zoom.is_closing() {
            return;
        }
        self.zoomed = !self.zoomed;
        self.pan_offset = if self.zoomed {
            let now = cx.background_executor().now();
            picture::magnify_at(self.natural_at(now), window.viewport_size(), pointer)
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

    fn step(&mut self, now: Instant, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(last) = self.last_frame.replace(now) {
            self.zoom.advance(now - last);
        }
        if self
            .resize
            .is_some_and(|(_, ramp)| cx.reduce_motion() || !ramp.moving(now))
        {
            self.resize = None;
        }
        if !self.zoom.settled() || self.resize.is_some() {
            window.request_animation_frame();
        }
        if self.zoom.closed() && !self.gone {
            self.gone = true;
            cx.defer_in(window, |_, _, cx| cx.emit(OverlayCloseRequested));
        }
    }

    fn natural_at(&self, now: Instant) -> Size<Pixels> {
        let Some((from, ramp)) = self.resize else {
            return self.natural;
        };
        let progress = ramp.at(now);
        size(
            from.width + (self.natural.width - from.width) * progress,
            from.height + (self.natural.height - from.height) * progress,
        )
    }

    fn set_natural(&mut self, natural: Size<Pixels>, now: Instant, cx: &App) {
        if self.natural == natural || self.zoom.is_closing() {
            return;
        }
        self.resize = (self.last_frame.is_some() && !cx.reduce_motion()).then(|| {
            let ramp = Ramp::new(0., 1., motion::STANDARD, now).eased(motion::ease_in_out);
            (self.natural_at(now), ramp)
        });
        self.natural = natural;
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
        let now = cx.background_executor().now();
        let decoded = if self.image.animated {
            lemon_components::picture::frame(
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
        if let Some(Ok(decoded)) = &decoded {
            self.set_natural(decoded.size(0).map(|side| px(side.0 as f32)), now, cx);
        }
        self.step(now, window, cx);
        let Placement {
            bounds,
            pan,
            pan_limit,
        } = picture::place(
            self.natural_at(now),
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
        let content_bounds = snap_edges(shape, window);
        let open = !self.zoom.is_closing();

        let mut backdrop = div()
            .id("image-backdrop")
            .absolute()
            .inset_0()
            .bg(rgba(0x000000cc))
            .opacity(pose.dim)
            .occlude()
            .on_click(cx.listener(|this, _, _, cx| this.close(cx)));

        let picture = |source: Arc<RenderImage>| {
            // Fit to the animation's unrounded rectangle, then snap the painted edges once.
            let fitted = ObjectFit::Contain.get_bounds(shape, source.size(0));
            let fitted = snap_edges(fitted, window);
            let offset = fitted.origin - content_bounds.origin;
            img(source)
                .absolute()
                .left(offset.x)
                .top(offset.y)
                .w(fitted.size.width)
                .h(fitted.size.height)
                .object_fit(ObjectFit::Fill)
                .rounded(radius)
        };
        let full_opacity = if still.is_some() {
            self.resize.map_or(1., |(_, ramp)| ramp.at(now))
        } else {
            1.
        };
        let full = match decoded {
            Some(Ok(decoded)) => Some(picture(decoded).id("preview-image").opacity(full_opacity)),
            _ => None,
        };
        let loading = full.is_none() && !failed && open;
        let mut content = div()
            .id("image-preview-content")
            .absolute()
            .left(content_bounds.origin.x)
            .top(content_bounds.origin.y)
            .w(content_bounds.size.width)
            .h(content_bounds.size.height)
            .occlude()
            .opacity(pose.opacity)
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
                    this.toggle_zoom(event.position(), window, cx);
                }));
            } else {
                let follow =
                    || cx.listener(move |this, event, _, cx| this.pan(event, pan_limit, cx));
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

fn snap_edges(bounds: Bounds<Pixels>, window: &Window) -> Bounds<Pixels> {
    Bounds::from_corners(
        window.pixel_snap_point(bounds.origin),
        window.pixel_snap_point(bounds.bottom_right()),
    )
}
