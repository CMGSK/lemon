//! What the capture stream asks the compositor for, and what it agreed to.

use std::io::Cursor;

use pipewire::spa;
use spa::param::ParamType;
use spa::param::format::{FormatProperties, MediaSubtype, MediaType};
use spa::param::format_utils::parse_format;
use spa::param::video::{VideoFormat, VideoInfoRaw};
use spa::pod::serialize::PodSerializer;
use spa::pod::{ChoiceValue, Object, Pod, Property, PropertyFlags, Value, object, property};
use spa::utils::{Choice, ChoiceEnum, ChoiceFlags, Fraction, Rectangle, SpaTypes};

use super::cpu::PixelFormat;

/// `DRM_FORMAT_MOD_LINEAR`, the only layout VA-API is sure to import.
const LINEAR: u64 = 0;

/// The format both sides settled on.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Format {
    pub pixels: PixelFormat,
    pub width: u32,
    pub height: u32,
    /// Set when frames arrive as DMA-BUFs.
    pub modifier: Option<u64>,
}

/// The formats to offer, most wanted first: linear DMA-BUFs when `dmabuf`,
/// then shared memory. Capped at `fps` frames a second.
pub fn offers(fps: u32, dmabuf: bool) -> Option<Vec<Vec<u8>>> {
    let mut offers = Vec::new();
    if dmabuf {
        let mut format = video_format(fps);
        format.properties.push(linear_modifier());
        offers.push(serialize(format)?);
    }
    offers.push(serialize(video_format(fps))?);
    Some(offers)
}

/// The format in a `Format` param, or `None` when it is not one we offered.
pub fn parse(pod: &Pod) -> Option<Format> {
    let (media_type, media_subtype) = parse_format(pod).ok()?;
    if media_type != MediaType::Video || media_subtype != MediaSubtype::Raw {
        return None;
    }
    let mut info = VideoInfoRaw::new();
    info.parse(pod).ok()?;
    let pixels = match info.format() {
        VideoFormat::BGRx => PixelFormat::Bgrx,
        VideoFormat::BGRA => PixelFormat::Bgra,
        VideoFormat::RGBx => PixelFormat::Rgbx,
        VideoFormat::RGBA => PixelFormat::Rgba,
        _ => return None,
    };
    let size = info.size();
    let has_modifier = info.flags().bits() & spa::sys::SPA_VIDEO_FLAG_MODIFIER != 0;
    Some(Format {
        pixels,
        width: size.width,
        height: size.height,
        modifier: has_modifier.then(|| info.modifier()),
    })
}

/// The `Buffers` param that asks for the memory `format` was agreed for.
pub fn buffers(format: &Format) -> Option<Vec<u8>> {
    let data_types = if format.modifier.is_some() {
        1 << spa::buffer::DataType::DmaBuf.as_raw()
    } else {
        (1 << spa::buffer::DataType::MemFd.as_raw()) | (1 << spa::buffer::DataType::MemPtr.as_raw())
    };
    serialize(Object {
        type_: SpaTypes::ObjectParamBuffers.as_raw(),
        id: ParamType::Buffers.as_raw(),
        properties: vec![Property::new(
            spa::sys::SPA_PARAM_BUFFERS_dataType,
            Value::Choice(ChoiceValue::Int(Choice(
                ChoiceFlags::empty(),
                ChoiceEnum::Flags {
                    default: data_types,
                    flags: Vec::new(),
                },
            ))),
        )],
    })
}

fn video_format(fps: u32) -> Object {
    let fps = fps.max(1);
    object!(
        SpaTypes::ObjectParamFormat,
        ParamType::EnumFormat,
        property!(FormatProperties::MediaType, Id, MediaType::Video),
        property!(FormatProperties::MediaSubtype, Id, MediaSubtype::Raw),
        property!(
            FormatProperties::VideoFormat,
            Choice,
            Enum,
            Id,
            VideoFormat::BGRx,
            VideoFormat::BGRx,
            VideoFormat::BGRA,
            VideoFormat::RGBx,
            VideoFormat::RGBA,
        ),
        property!(
            FormatProperties::VideoSize,
            Choice,
            Range,
            Rectangle,
            Rectangle {
                width: 1920,
                height: 1080
            },
            Rectangle {
                width: 1,
                height: 1
            },
            Rectangle {
                width: 8192,
                height: 8192
            }
        ),
        // Frames come when the screen changes, up to the maximum.
        property!(
            FormatProperties::VideoFramerate,
            Choice,
            Range,
            Fraction,
            Fraction { num: 0, denom: 1 },
            Fraction { num: 0, denom: 1 },
            Fraction { num: fps, denom: 1 }
        ),
        property!(
            FormatProperties::VideoMaxFramerate,
            Choice,
            Range,
            Fraction,
            Fraction { num: fps, denom: 1 },
            Fraction { num: 1, denom: 1 },
            Fraction { num: fps, denom: 1 }
        ),
    )
}

/// Linear only, and the compositor must agree to it rather than pick.
fn linear_modifier() -> Property {
    Property {
        key: FormatProperties::VideoModifier.as_raw(),
        flags: PropertyFlags::MANDATORY,
        value: Value::Long(LINEAR as i64),
    }
}

fn serialize(object: Object) -> Option<Vec<u8>> {
    PodSerializer::serialize(Cursor::new(Vec::new()), &Value::Object(object))
        .map(|(bytes, _)| bytes.into_inner())
        .ok()
}
