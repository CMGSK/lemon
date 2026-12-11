//! What the capture stream asks the compositor for, and what it agreed to.

use std::io::Cursor;

use pipewire::spa;
use spa::param::ParamType;
use spa::param::format::{FormatProperties, MediaSubtype, MediaType};
use spa::param::format_utils::parse_format;
use spa::param::video::{VideoFormat, VideoInfoRaw};
use spa::pod::serialize::PodSerializer;
use spa::pod::{
    CanonicalFixedSizedPod, ChoiceValue, Object, Pod, Property, PropertyFlags, Value, object,
    property,
};
use spa::utils::{Choice, ChoiceEnum, ChoiceFlags, Fraction, Id, Rectangle, SpaTypes};

use super::cpu::PixelFormat;

/// The pixel formats we read, most wanted first (8-bit, then 10-bit for HDR/wide-gamut displays).
const PIXELS: [(PixelFormat, VideoFormat); 10] = [
    (PixelFormat::Bgrx, VideoFormat::BGRx),
    (PixelFormat::Bgra, VideoFormat::BGRA),
    (PixelFormat::Rgbx, VideoFormat::RGBx),
    (PixelFormat::Rgba, VideoFormat::RGBA),
    (PixelFormat::Xrgb, VideoFormat::xRGB),
    (PixelFormat::Argb, VideoFormat::ARGB),
    (PixelFormat::Xrgb210Le, VideoFormat::xRGB_210LE),
    (PixelFormat::Argb210Le, VideoFormat::ARGB_210LE),
    (PixelFormat::Xbgr210Le, VideoFormat::xBGR_210LE),
    (PixelFormat::Abgr210Le, VideoFormat::ABGR_210LE),
];

/// The format both sides settled on.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Format {
    pub pixels: PixelFormat,
    pub width: u32,
    pub height: u32,
    /// Set when frames arrive as DMA-BUFs.
    pub modifier: Option<u64>,
}

/// The formats to offer, most wanted first: DMA-BUFs in the layouts the GPU
/// reads, then shared memory. Capped at `fps` frames a second.
pub fn offers(fps: u32, dmabuf: &[(PixelFormat, Vec<u64>)]) -> Option<Vec<Vec<u8>>> {
    let mut offers = Vec::new();
    for (pixels, modifiers) in dmabuf {
        let (Some(&(_, format)), Some(modifiers)) = (
            PIXELS.iter().find(|(p, _)| p == pixels),
            modifier_choice(modifiers),
        ) else {
            continue;
        };
        let mut format = video_format(fps, &[format])?;
        format.properties.push(modifiers);
        offers.push(serialize(format)?);
    }
    offers.push(serialize(video_format(
        fps,
        &PIXELS.map(|(_, format)| format),
    )?)?);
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
    let (pixels, _) = *PIXELS.iter().find(|(_, format)| *format == info.format())?;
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
                    flags: vec![data_types],
                },
            ))),
        )],
    })
}

fn video_format(fps: u32, formats: &[VideoFormat]) -> Option<Object> {
    let fps = fps.max(1);
    let mut object = object!(
        SpaTypes::ObjectParamFormat,
        ParamType::EnumFormat,
        property!(FormatProperties::MediaType, Id, MediaType::Video),
        property!(FormatProperties::MediaSubtype, Id, MediaSubtype::Raw),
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
        // Frames come when the screen changes. Keep `max` wide (1000 fps) so
        // fixed-refresh high-Hz portals (144/165/240 Hz) still negotiate when
        // the user picks 30/60 fps; `default = fps` still caps portals that honor it.
        property!(
            FormatProperties::VideoFramerate,
            Choice,
            Range,
            Fraction,
            Fraction { num: 0, denom: 1 },
            Fraction { num: 0, denom: 1 },
            Fraction {
                num: 1000,
                denom: 1
            }
        ),
        property!(
            FormatProperties::VideoMaxFramerate,
            Choice,
            Range,
            Fraction,
            Fraction { num: fps, denom: 1 },
            Fraction { num: 1, denom: 1 },
            Fraction {
                num: 1000,
                denom: 1
            }
        ),
    );
    object.properties.push(Property::new(
        FormatProperties::VideoFormat.as_raw(),
        enumeration(
            formats.iter().map(|format| Id(format.as_raw())),
            ChoiceValue::Id,
        )?,
    ));
    Some(object)
}

/// One of `modifiers`, which the compositor must pick from. `None` when empty.
fn modifier_choice(modifiers: &[u64]) -> Option<Property> {
    Some(Property {
        key: FormatProperties::VideoModifier.as_raw(),
        flags: PropertyFlags::MANDATORY
            | PropertyFlags::from_bits_retain(spa::sys::SPA_POD_PROP_FLAG_DONT_FIXATE),
        value: enumeration(modifiers.iter().map(|&m| m as i64), ChoiceValue::Long)?,
    })
}

/// A choice of `values`, the first as the default. `None` when empty.
fn enumeration<T: CanonicalFixedSizedPod + Copy>(
    values: impl IntoIterator<Item = T>,
    choice: fn(Choice<T>) -> ChoiceValue,
) -> Option<Value> {
    let alternatives: Vec<T> = values.into_iter().collect();
    let default = *alternatives.first()?;
    Some(Value::Choice(choice(Choice(
        ChoiceFlags::empty(),
        ChoiceEnum::Enum {
            default,
            alternatives,
        },
    ))))
}

fn serialize(object: Object) -> Option<Vec<u8>> {
    PodSerializer::serialize(Cursor::new(Vec::new()), &Value::Object(object))
        .map(|(bytes, _)| bytes.into_inner())
        .ok()
}
