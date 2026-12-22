use anyhow::{Context as _, Result, anyhow};
use gstreamer as gst;
use gstreamer::prelude::*;
use gstreamer_allocators as gst_alloc;
use str0m::format::Codec;

use crate::codec::elements::{set_if_present, software_threads};

#[derive(Clone, Copy)]
pub(super) enum Decoder {
    Nvdec(&'static str),
    Vaapi(&'static str),
    Software(&'static str),
}

impl Decoder {
    pub fn select(codec: Codec, software: bool) -> Result<Self> {
        let (nvdec, vaapi, fallback) = match codec {
            Codec::H264 => ("nvh264dec", "vah264dec", "avdec_h264"),
            Codec::Av1 => ("nvav1dec", "vaav1dec", "av1dec"),
            Codec::Vp9 => ("nvvp9dec", "vavp9dec", "vp9dec"),
            Codec::Vp8 => ("nvvp8dec", "vavp8dec", "vp8dec"),
            other => return Err(unsupported(other)),
        };
        let usable = |factory: &str, disabled_by: &str| {
            !software
                && std::env::var_os(disabled_by).is_none()
                && gst::ElementFactory::find(factory).is_some()
        };
        Ok(if usable(nvdec, "LK_DISABLE_NVDEC") {
            Self::Nvdec(nvdec)
        } else if usable(vaapi, "LK_DISABLE_VAAPI_DECODER") {
            Self::Vaapi(vaapi)
        } else {
            Self::Software(fallback)
        })
    }

    pub fn hardware(self) -> bool {
        !matches!(self, Self::Software(_))
    }

    pub fn zero_copy(self) -> bool {
        matches!(self, Self::Vaapi(_)) && std::env::var_os("LK_VAAPI_NO_DMABUF").is_none()
    }

    pub fn implementation(self) -> String {
        match self {
            Self::Nvdec(factory) => format!("NVDEC ({factory})"),
            Self::Vaapi(factory) => format!("VA-API ({factory})"),
            Self::Software(factory) => format!("{factory} (SW)"),
        }
    }

    pub fn element(self) -> Result<gst::Element> {
        let (Self::Nvdec(factory) | Self::Vaapi(factory) | Self::Software(factory)) = self;
        let decoder = gst::ElementFactory::make(factory)
            .name("vid_dec")
            .build()
            .with_context(|| format!("create {factory}"))?;
        set_if_present(&decoder, "discard-corrupted-frames", true);
        if decoder.has_property("compliance") {
            decoder.set_property_from_str("compliance", "flexible");
        }
        if !self.hardware() {
            set_threads(&decoder);
        }
        Ok(decoder)
    }
}

fn set_threads(decoder: &gst::Element) {
    let threads = software_threads();
    if decoder.has_property("thread-type") {
        decoder.set_property_from_str("thread-type", "slice");
    }
    if decoder.has_property("max-threads") {
        decoder.set_property("max-threads", threads as i32);
    } else if decoder.has_property("n-threads") {
        decoder.set_property("n-threads", threads);
    } else {
        set_if_present(decoder, "threads", threads);
    }
}

pub(super) fn input_caps(codec: Codec) -> Result<gst::Caps> {
    Ok(match codec {
        Codec::H264 => gst::Caps::builder("video/x-h264")
            .field("stream-format", "byte-stream")
            .field("alignment", "au")
            .build(),
        Codec::Av1 => gst::Caps::builder("video/x-av1")
            .field("stream-format", "obu-stream")
            .field("alignment", "tu")
            .build(),
        Codec::Vp9 => gst::Caps::new_empty_simple("video/x-vp9"),
        Codec::Vp8 => gst::Caps::new_empty_simple("video/x-vp8"),
        other => return Err(unsupported(other)),
    })
}

pub(super) fn parser(codec: Codec) -> Result<Option<gst::Element>> {
    let factory = match codec {
        Codec::H264 => "h264parse",
        Codec::Av1 => "av1parse",
        Codec::Vp9 => "vp9parse",
        _ => return Ok(None),
    };
    let parser = gst::ElementFactory::make(factory)
        .build()
        .with_context(|| format!("create {factory}"))?;
    Ok(Some(parser))
}

pub(super) fn converter() -> Result<gst::Element> {
    let converter = gst::ElementFactory::make("videoconvert").build()?;
    set_if_present(&converter, "n-threads", 2u32);
    Ok(converter)
}

pub(super) fn output_caps(zero_copy: bool) -> gst::Caps {
    let nv12 = gst::Caps::builder("video/x-raw")
        .field("format", "NV12")
        .build();
    if !zero_copy {
        return nv12;
    }
    let mut caps = gst::Caps::builder("video/x-raw")
        .features([gst_alloc::CAPS_FEATURE_MEMORY_DMABUF])
        .field("format", "DMA_DRM")
        .build();
    caps.merge(nv12);
    caps
}

fn unsupported(codec: Codec) -> anyhow::Error {
    anyhow!("unsupported decode codec: {codec:?}")
}
