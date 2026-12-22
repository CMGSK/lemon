use anyhow::{Context as _, Result};
use gstreamer as gst;
use gstreamer::glib;
use gstreamer::prelude::*;

use crate::codec::backend::Backend;

const AV1_KEY_INT_MAX: u32 = 1024;

pub(super) fn implementation(backend: Backend) -> String {
    match backend {
        Backend::VaH264 => "VAAPI H264 (GStreamer)".to_owned(),
        Backend::VaAv1 => "VAAPI AV1 (GStreamer)".to_owned(),
        Backend::VaVp9 => "VAAPI VP9 (GStreamer)".to_owned(),
        Backend::NvH264(factory) => format!("NVENC H264 ({factory})"),
        Backend::NvAv1(factory) => format!("NVENC AV1 ({factory})"),
        Backend::OpenH264 => "OpenH264 (GStreamer)".to_owned(),
        Backend::Vp9Sw => "libvpx VP9 (GStreamer)".to_owned(),
        Backend::Av1Sw => "libaom AV1 (GStreamer)".to_owned(),
    }
}

pub(super) fn encoder(
    backend: Backend,
    width: u32,
    fps: u32,
    bitrate_bps: u64,
) -> Result<gst::Element> {
    let gop = fps * 10;
    let encoder = match backend {
        Backend::VaH264 => va_h264(gop),
        Backend::VaAv1 => va_av1(),
        Backend::VaVp9 => va_vp9(gop),
        Backend::NvH264(factory) => nvenc(factory, gop),
        Backend::NvAv1(factory) => nvenc(factory, AV1_KEY_INT_MAX),
        Backend::OpenH264 => open_h264(gop),
        Backend::Vp9Sw => software_vp9(gop, width),
        Backend::Av1Sw => software_av1(),
    }?;
    set_bitrate(backend, &encoder, bitrate_bps);
    Ok(encoder)
}

pub(super) fn set_bitrate(backend: Backend, encoder: &gst::Element, bitrate_bps: u64) {
    let kbps = (bitrate_bps / 1000).max(100) as u32;
    let buffer_kbits = kbps / 4;
    match backend {
        Backend::VaVp9 => encoder.set_property("bitrate", kbps),
        Backend::VaH264 | Backend::VaAv1 => {
            encoder.set_property("bitrate", kbps);
            encoder.set_property("cpb-size", buffer_kbits);
        }
        Backend::NvH264(_) | Backend::NvAv1(_) => {
            encoder.set_property("bitrate", kbps);
            set_if_present(encoder, "vbv-buffer-size", buffer_kbits);
        }
        Backend::Av1Sw => encoder.set_property("target-bitrate", kbps),
        Backend::OpenH264 => {
            encoder.set_property("bitrate", bitrate_bps.min(u64::from(u32::MAX)) as u32);
        }
        Backend::Vp9Sw => {
            encoder.set_property("target-bitrate", bitrate_bps.min(i32::MAX as u64) as i32);
        }
    }
}

pub(super) fn output_filters(backend: Backend) -> Result<Vec<gst::Element>> {
    let h264 = gst::Caps::builder("video/x-h264")
        .field("stream-format", "byte-stream")
        .field("alignment", "au");
    Ok(match backend {
        Backend::VaH264 | Backend::NvH264(_) => vec![
            caps_filter(&h264.field("profile", "constrained-baseline").build())?,
            h264_parser()?,
        ],
        Backend::OpenH264 => vec![h264_parser()?, caps_filter(&h264.build())?],
        Backend::VaAv1 | Backend::NvAv1(_) | Backend::Av1Sw => vec![caps_filter(
            &gst::Caps::builder("video/x-av1")
                .field("stream-format", "obu-stream")
                .field("alignment", "tu")
                .build(),
        )?],
        Backend::VaVp9 | Backend::Vp9Sw => Vec::new(),
    })
}

fn va_h264(gop: u32) -> Result<gst::Element> {
    let encoder = make("vah264enc", |encoder| {
        encoder
            .property("b-frames", 0u32)
            .property("ref-frames", 1u32)
            .property("key-int-max", gop)
            .property("target-usage", 7u32)
            .property_from_str("rate-control", "cbr")
    })?;
    set_if_present(&encoder, "b-pyramid", false);
    Ok(encoder)
}

fn va_av1() -> Result<gst::Element> {
    // CBR: AMD ignores the buffer size for VBR keyframes, which stalls the audio.
    let encoder = make("vaav1enc", |encoder| {
        encoder
            .property("ref-frames", 1u32)
            .property("key-int-max", AV1_KEY_INT_MAX)
            .property("target-usage", 7u32)
            .property_from_str("rate-control", "cbr")
    })?;
    set_if_present(&encoder, "hierarchical-level", 1u32);
    set_if_present(&encoder, "gf-group-size", 1u32);
    Ok(encoder)
}

fn va_vp9(gop: u32) -> Result<gst::Element> {
    let encoder = make("vavp9enc", |encoder| {
        encoder
            .property("key-int-max", gop)
            .property("target-usage", 7u32)
    })?;
    set_if_present(&encoder, "ref-frames", 1u32);
    set_if_present(&encoder, "hierarchical-level", 1u32);
    set_if_present(&encoder, "gf-group-size", 1u32);
    Ok(encoder)
}

fn nvenc(factory: &str, gop: u32) -> Result<gst::Element> {
    let encoder = make(factory, |encoder| encoder)?;
    let gop = gop.to_string();
    for (name, value) in [
        ("rc-mode", "cbr"),
        ("preset", "p4"),
        ("tune", "ultra-low-latency"),
        ("zerolatency", "true"),
        ("zero-reorder-delay", "true"),
        ("b-frames", "0"),
        ("bframes", "0"),
        ("gop-size", &gop),
        ("repeat-sequence-header", "true"),
    ] {
        if encoder.has_property(name) {
            encoder.set_property_from_str(name, value);
        }
    }
    Ok(encoder)
}

fn open_h264(gop: u32) -> Result<gst::Element> {
    make("openh264enc", |encoder| {
        encoder
            .property("gop-size", gop)
            .property_from_str("usage-type", "screen")
            .property_from_str("rate-control", "bitrate")
    })
}

fn software_vp9(gop: u32, width: u32) -> Result<gst::Element> {
    let encoder = make("vp9enc", |encoder| {
        encoder
            .property("deadline", 1i64)
            .property("cpu-used", 8i32)
            .property("lag-in-frames", 0i32)
            .property("row-mt", true)
            .property("keyframe-max-dist", gop as i32)
            .property_from_str("end-usage", "cbr")
    })?;
    set_if_present(&encoder, "threads", software_threads() as i32);
    set_if_present(
        &encoder,
        "tile-columns",
        if width >= 1280 { 2i32 } else { 1 },
    );
    set_if_present(&encoder, "auto-alt-ref", false);
    Ok(encoder)
}

fn software_av1() -> Result<gst::Element> {
    let encoder = make("av1enc", |encoder| {
        encoder
            .property("cpu-used", 8i32)
            .property("lag-in-frames", 0u32)
            .property_from_str("usage-profile", "realtime")
    })?;
    set_if_present(&encoder, "threads", software_threads());
    set_if_present(&encoder, "row-mt", true);
    set_if_present(&encoder, "tile-columns", 2u32);
    Ok(encoder)
}

fn software_threads() -> u32 {
    std::thread::available_parallelism().map_or(2, |threads| threads.get().clamp(2, 4) as u32)
}

type Builder<'a> = gst::element_factory::ElementBuilder<'a>;

fn make(factory: &str, configure: impl FnOnce(Builder<'_>) -> Builder<'_>) -> Result<gst::Element> {
    configure(gst::ElementFactory::make(factory).name("vid_enc"))
        .build()
        .with_context(|| format!("create {factory}"))
}

fn set_if_present(element: &gst::Element, name: &str, value: impl Into<glib::Value>) {
    if element.has_property(name) {
        element.set_property(name, value);
    }
}

fn caps_filter(caps: &gst::Caps) -> Result<gst::Element> {
    Ok(gst::ElementFactory::make("capsfilter")
        .property("caps", caps)
        .build()?)
}

fn h264_parser() -> Result<gst::Element> {
    Ok(gst::ElementFactory::make("h264parse")
        .property("config-interval", -1i32)
        .build()?)
}
