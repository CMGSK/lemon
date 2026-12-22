use gstreamer as gst;
use gstreamer::glib;
use gstreamer::prelude::*;

pub(super) fn software_threads() -> u32 {
    std::thread::available_parallelism().map_or(2, |threads| threads.get().clamp(2, 4) as u32)
}

pub(super) fn set_if_present(element: &gst::Element, name: &str, value: impl Into<glib::Value>) {
    if element.has_property(name) {
        element.set_property(name, value);
    }
}
