//! Choose the encoder once for both capture planning and pipeline creation.
use std::sync::OnceLock;

use crate::voice::share_settings::Encoder;
use gstreamer as gst;
use str0m::format::Codec;

fn probe_va_encoder(factory: &'static str) -> Option<&'static str> {
    if std::env::var_os("LK_DISABLE_VAAPI_ENCODER").is_some() || gst::init().is_err() {
        return None;
    }
    gst::ElementFactory::find(factory).map(|_| factory)
}

fn va_encoder_factory(codec: Codec) -> Option<&'static str> {
    static H264: OnceLock<Option<&'static str>> = OnceLock::new();
    static AV1: OnceLock<Option<&'static str>> = OnceLock::new();
    static VP9: OnceLock<Option<&'static str>> = OnceLock::new();
    match codec {
        Codec::H264 => *H264.get_or_init(|| probe_va_encoder("vah264enc")),
        Codec::Av1 => *AV1.get_or_init(|| probe_va_encoder("vaav1enc")),
        Codec::Vp9 => *VP9.get_or_init(|| probe_va_encoder("vavp9enc")),
        _ => None,
    }
}

fn probe_nv_encoder(candidates: &[&'static str]) -> Option<&'static str> {
    if std::env::var_os("LK_DISABLE_NVENC").is_some() || gst::init().is_err() {
        return None;
    }
    candidates
        .iter()
        .copied()
        .find(|name| gst::ElementFactory::find(name).is_some())
}

pub(super) fn nv_encoder_factory(codec: Codec) -> Option<&'static str> {
    static H264: OnceLock<Option<&'static str>> = OnceLock::new();
    static AV1: OnceLock<Option<&'static str>> = OnceLock::new();
    match codec {
        Codec::H264 => *H264.get_or_init(|| probe_nv_encoder(&["nvh264enc", "nvautogpuh264enc"])),
        Codec::Av1 => *AV1.get_or_init(|| probe_nv_encoder(&["nvav1enc", "nvautogpuav1enc"])),
        _ => None,
    }
}

/// Whether `setting` will run on a VA-API hardware encoder (and can therefore
/// ingest zero-copy NV12 `memory:VAMemory` frames straight from `vapostproc`).
pub fn will_encode_on_gpu(setting: Encoder) -> bool {
    Backend::select(setting).is_vaapi()
}
pub(in crate::voice) fn same_va_display(
    a: Option<&gst::Context>,
    b: Option<&gst::Context>,
) -> bool {
    let (Some(a), Some(b)) = (a, b) else {
        return false;
    };
    let Ok(da) = a.structure().get::<gst::Object>("gst-display") else {
        return false;
    };
    let Ok(db) = b.structure().get::<gst::Object>("gst-display") else {
        return false;
    };
    da == db
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Backend {
    VaH264,
    VaAv1,
    VaVp9,
    NvH264(&'static str),
    NvAv1(&'static str),
    OpenH264,
    Vp9Sw,
    Av1Sw,
}

impl Backend {
    pub(super) fn select(setting: Encoder) -> Self {
        match setting {
            Encoder::H264Gpu => {
                if va_encoder_factory(Codec::H264).is_some() {
                    Backend::VaH264
                } else if let Some(nv) = nv_encoder_factory(Codec::H264) {
                    Backend::NvH264(nv)
                } else {
                    Backend::OpenH264
                }
            }
            Encoder::H264Cpu => Backend::OpenH264,
            Encoder::Vp9 if va_encoder_factory(Codec::Vp9).is_some() => Backend::VaVp9,
            Encoder::Vp9 => Backend::Vp9Sw,
            Encoder::Av1 => {
                if va_encoder_factory(Codec::Av1).is_some() {
                    Backend::VaAv1
                } else if let Some(nv) = nv_encoder_factory(Codec::Av1) {
                    Backend::NvAv1(nv)
                } else {
                    Backend::Av1Sw
                }
            }
        }
    }
    pub(super) fn software(setting: Encoder) -> Self {
        match setting {
            Encoder::H264Gpu | Encoder::H264Cpu => Backend::OpenH264,
            Encoder::Av1 => Backend::Av1Sw,
            Encoder::Vp9 => Backend::Vp9Sw,
        }
    }
    pub(super) fn is_vaapi(self) -> bool {
        matches!(self, Self::VaH264 | Self::VaAv1 | Self::VaVp9)
    }

    pub(super) fn is_software(self) -> bool {
        matches!(self, Self::OpenH264 | Self::Vp9Sw | Self::Av1Sw)
    }
}
