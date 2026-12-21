//! Holds the place of the stream surface in the layout: the frame, letterboxed
//! into the element's bounds, is where the native surface goes.

use std::rc::Rc;

use gpui_kit::*;

use crate::stream::video_surface::StreamSurface;

pub struct StreamSurfaceElement {
    surface: Rc<StreamSurface>,
    frame: Size<DevicePixels>,
}

/// Fills its parent, with the stream contained at its `frame` size.
pub fn stream_surface(
    surface: Rc<StreamSurface>,
    (width, height): (u32, u32),
) -> StreamSurfaceElement {
    StreamSurfaceElement {
        surface,
        frame: size(DevicePixels(width as i32), DevicePixels(height as i32)),
    }
}

impl Element for StreamSurfaceElement {
    type RequestLayoutState = ();
    type PrepaintState = ();

    fn id(&self) -> Option<ElementId> {
        None
    }

    fn source_location(&self) -> Option<&'static core::panic::Location<'static>> {
        None
    }

    fn request_layout(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        window: &mut Window,
        cx: &mut App,
    ) -> (LayoutId, Self::RequestLayoutState) {
        let mut style = Style::default();
        style.size.width = relative(1.).into();
        style.size.height = relative(1.).into();
        (window.request_layout(style, [], cx), ())
    }

    fn prepaint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        _: &mut Self::RequestLayoutState,
        window: &mut Window,
        _: &mut App,
    ) -> Self::PrepaintState {
        let fitted = ObjectFit::Contain.get_bounds(bounds, self.frame);
        self.surface
            .place(fitted.to_device_pixels(window.scale_factor()));
    }

    fn paint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        _: Bounds<Pixels>,
        _: &mut Self::RequestLayoutState,
        _: &mut Self::PrepaintState,
        _: &mut Window,
        _: &mut App,
    ) {
    }
}
