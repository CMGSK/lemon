use super::cpu::PixelFormat;

const NAMES: [(PixelFormat, &str); 10] = [
    (PixelFormat::Bgrx, "XR24"),
    (PixelFormat::Bgra, "AR24"),
    (PixelFormat::Rgbx, "XB24"),
    (PixelFormat::Rgba, "AB24"),
    (PixelFormat::Xrgb, "BX24"),
    (PixelFormat::Argb, "BA24"),
    (PixelFormat::Xrgb210Le, "XR30"),
    (PixelFormat::Argb210Le, "AR30"),
    (PixelFormat::Xbgr210Le, "XB30"),
    (PixelFormat::Abgr210Le, "AB30"),
];

pub fn name(pixels: PixelFormat) -> &'static str {
    NAMES
        .iter()
        .find(|(known, _)| *known == pixels)
        .map_or("", |(_, name)| name)
}

pub fn code(pixels: PixelFormat) -> Option<u32> {
    let name = name(pixels).as_bytes().try_into().ok()?;
    Some(u32::from_le_bytes(name))
}

pub fn pixels(code: u32) -> Option<PixelFormat> {
    NAMES
        .iter()
        .find(|(_, name)| name.as_bytes() == code.to_le_bytes())
        .map(|(pixels, _)| *pixels)
}
