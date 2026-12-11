use str0m::format::Codec;

/// Whether an encoded access unit carries a random-access keyframe for `codec`.
pub fn is_keyframe(codec: Codec, data: &[u8]) -> bool {
    match codec {
        Codec::H264 => is_h264_keyframe(data),
        Codec::Av1 => is_av1_keyframe(data),
        Codec::Vp9 => is_vp9_keyframe(data),
        Codec::Vp8 => data.first().is_some_and(|&byte| byte & 0x01 == 0),
        _ => false,
    }
}

fn is_h264_keyframe(data: &[u8]) -> bool {
    let mut i = 0;
    while i + 3 < data.len() {
        let start_len = if data[i] == 0 && data[i + 1] == 0 && data[i + 2] == 1 {
            3
        } else if i + 4 < data.len()
            && data[i] == 0
            && data[i + 1] == 0
            && data[i + 2] == 0
            && data[i + 3] == 1
        {
            4
        } else {
            i += 1;
            continue;
        };
        let nal_idx = i + start_len;
        if nal_idx < data.len() && (data[nal_idx] & 0x1F) == 5 {
            return true;
        }
        i = nal_idx;
    }
    false
}

/// An AV1 random-access temporal unit opens with a Sequence Header OBU (type 1),
/// optionally preceded by a Temporal Delimiter OBU (type 2).
fn is_av1_keyframe(data: &[u8]) -> bool {
    let mut i = 0;
    while i < data.len() {
        let header = data[i];
        let obu_type = (header >> 3) & 0x0F;
        if obu_type == 1 {
            return true;
        }
        if obu_type == 6 || obu_type == 3 {
            // Reached a frame without seeing a sequence header.
            return false;
        }
        let has_extension = header & 0x04 != 0;
        let has_size = header & 0x02 != 0;
        let header_end = i + 1 + usize::from(has_extension);
        if !has_size || header_end > data.len() {
            return false;
        }
        let mut size = 0usize;
        let mut leb_len = 0usize;
        for (k, &byte) in data[header_end..].iter().take(5).enumerate() {
            size |= usize::from(byte & 0x7F) << (7 * k);
            leb_len = k + 1;
            if byte & 0x80 == 0 {
                break;
            }
        }
        let Some(next) = header_end
            .checked_add(leb_len)
            .and_then(|p| p.checked_add(size))
        else {
            return false;
        };
        if next <= i || next > data.len() {
            return false;
        }
        i = next;
    }
    false
}

/// Reads `frame_type` from a VP9 uncompressed header (VP9 spec 6.2), which
/// starts with frame_marker(2), profile_low(1), profile_high(1), a reserved
/// bit for profile 3, show_existing_frame(1), then frame_type(1), 0 for a key.
pub(super) fn is_vp9_keyframe(frame: &[u8]) -> bool {
    let Some(&byte) = frame.first() else {
        return false;
    };
    if byte >> 6 != 0b10 {
        return false;
    }
    let profile = ((byte >> 5) & 1) | (((byte >> 4) & 1) << 1);
    let show_existing_frame_bit = if profile == 3 { 2 } else { 3 };
    let show_existing_frame = (byte >> show_existing_frame_bit) & 1;
    let frame_type = (byte >> (show_existing_frame_bit - 1)) & 1;
    show_existing_frame == 0 && frame_type == 0
}
