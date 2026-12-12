//! AV1 frame layout of livekit-client's FrameCryptor (`av1Utils.ts`).
//!
//! The RTP packetizer parses OBUs, so an AV1 frame keeps its OBU structure:
//! OBU headers, size fields and the first payload byte of frame / frame-header
//! OBUs stay clear and form the AAD, the rest of each payload is encrypted in
//! place. The IV, key index and GCM tag ride in a trailing metadata OBU:
//! `[0x2A][32]['L']['K'][1][key_index][12B IV][16B tag]`.

use std::borrow::Cow;
use std::ops::Range;

use super::{IV_LENGTH, TAG_LEN};

const OBU_TEMPORAL_DELIMITER: u8 = 2;
const OBU_FRAME_HEADER: u8 = 3;
const OBU_METADATA: u8 = 5;
const OBU_FRAME: u8 = 6;
const OBU_TILE_LIST: u8 = 8;
const OBU_PADDING: u8 = 15;

const HAS_SIZE_FIELD: u8 = 0x02;
const HAS_EXTENSION: u8 = 0x04;

const METADATA_HEADER: u8 = (OBU_METADATA << 3) | HAS_SIZE_FIELD;
const METADATA_PAYLOAD_LEN: usize = 32;
const METADATA_LEN: usize = 2 + METADATA_PAYLOAD_LEN;
const METADATA_MAGIC: [u8; 3] = [0x4C, 0x4B, 1];

pub struct Metadata {
    pub key_index: u8,
    pub iv: [u8; IV_LENGTH],
    pub tag: [u8; TAG_LEN],
}

impl Metadata {
    pub fn obu(&self) -> [u8; METADATA_LEN] {
        let mut out = [0u8; METADATA_LEN];
        out[0] = METADATA_HEADER;
        out[1] = METADATA_PAYLOAD_LEN as u8;
        out[2..5].copy_from_slice(&METADATA_MAGIC);
        out[5] = self.key_index;
        out[6..18].copy_from_slice(&self.iv);
        out[18..].copy_from_slice(&self.tag);
        out
    }

    fn parse(payload: &[u8]) -> Option<Self> {
        if payload.len() != METADATA_PAYLOAD_LEN || payload[..3] != METADATA_MAGIC {
            return None;
        }
        Some(Self {
            key_index: payload[3],
            iv: payload[4..16].try_into().ok()?,
            tag: payload[16..32].try_into().ok()?,
        })
    }
}

/// Splits an encrypted frame into its OBUs and the trailing metadata OBU.
pub fn split_metadata(frame: &[u8]) -> Option<(&[u8], Metadata)> {
    if let Some(start) = frame.len().checked_sub(METADATA_LEN)
        && frame[start] == METADATA_HEADER
        && frame[start + 1] == METADATA_PAYLOAD_LEN as u8
        && let Some(meta) = Metadata::parse(&frame[start + 2..])
    {
        return Some((&frame[..start], meta));
    }
    // The metadata OBU may carry a non-minimal size field.
    let mut offset = 0;
    while offset < frame.len() {
        let obu = Obu::parse(frame, offset)?;
        obu.size_field?;
        if obu.obu_type == OBU_METADATA && obu.end == frame.len() {
            return Some((
                &frame[..offset],
                Metadata::parse(&frame[obu.payload_start..])?,
            ));
        }
        offset = obu.end;
    }
    None
}

const TEMPORAL_DELIMITER: [u8; 2] = [(OBU_TEMPORAL_DELIMITER << 3) | HAS_SIZE_FIELD, 0];

/// Rewrites an encoder's OBU stream the way libwebrtc's depacketizer hands it
/// over: one leading temporal delimiter, no tile lists or padding, and every
/// OBU with a minimal size field. Encrypting anything else breaks the AAD.
pub fn normalize(frame: &[u8]) -> Option<Vec<u8>> {
    let mut out = Vec::with_capacity(frame.len() + METADATA_LEN + 8);
    out.extend_from_slice(&TEMPORAL_DELIMITER);
    let mut offset = 0;
    while offset < frame.len() {
        let obu = Obu::parse(frame, offset)?;
        offset = obu.end;
        if matches!(
            obu.obu_type,
            OBU_TEMPORAL_DELIMITER | OBU_TILE_LIST | OBU_PADDING
        ) {
            continue;
        }
        out.push(frame[obu.start] | HAS_SIZE_FIELD);
        if obu.has_extension {
            out.push(frame[obu.start + 1]);
        }
        write_leb128(obu.end - obu.payload_start, &mut out);
        out.extend_from_slice(&frame[obu.payload_start..obu.end]);
    }
    Some(out)
}

/// The RTP packetizer drops the temporal delimiter. libwebrtc's depacketizer
/// puts it back, str0m's does not, and the sender authenticated it.
/// Reserves `TAG_LEN` extra bytes so `decrypt_av1` can append the GCM tag
/// without reallocating and copying the entire video frame.
pub fn with_temporal_delimiter_owned(obus: &[u8]) -> Vec<u8> {
    if obus
        .first()
        .is_some_and(|&header| (header >> 3) & 0x0F == OBU_TEMPORAL_DELIMITER)
    {
        let mut out = Vec::with_capacity(obus.len() + TAG_LEN);
        out.extend_from_slice(obus);
        return out;
    }
    let mut out = Vec::with_capacity(obus.len() + TEMPORAL_DELIMITER.len() + TAG_LEN);
    out.extend_from_slice(&TEMPORAL_DELIMITER);
    out.extend_from_slice(obus);
    out
}

/// Which bytes of an OBU stream are authenticated and which are encrypted.
pub struct Layout {
    aad: Vec<Range<usize>>,
    protected: Vec<Range<usize>>,
}

impl Layout {
    /// The layout of a stream of OBUs where only the last may lack a size field.
    pub fn of(data: &[u8]) -> Option<Self> {
        let mut layout = Self {
            aad: Vec::new(),
            protected: Vec::new(),
        };
        let mut offset = 0;
        while offset < data.len() {
            let obu = Obu::parse(data, offset)?;
            let clear = match obu.obu_type {
                OBU_FRAME_HEADER | OBU_FRAME => (obu.end - obu.payload_start).min(1),
                _ => 0,
            };
            layout.aad.push(obu.start..obu.payload_start + clear);
            if obu.payload_start + clear < obu.end {
                layout.protected.push(obu.payload_start + clear..obu.end);
            }
            offset = obu.end;
            if obu.size_field.is_none() {
                break;
            }
        }
        Some(layout)
    }

    /// The single contiguous protected range, when a frame has only one
    /// encrypted OBU (the common delta-frame case) and can be transformed in place.
    pub fn single_protected(&self) -> Option<Range<usize>> {
        match self.protected.as_slice() {
            [only] => Some(only.clone()),
            _ => None,
        }
    }

    /// Gathers the authenticated header bytes into `stack` when they fit,
    /// avoiding a heap allocation on typical AV1 frames.
    pub fn aad_buf<'a>(&self, data: &[u8], stack: &'a mut [u8; 64]) -> Cow<'a, [u8]> {
        let total: usize = self.aad.iter().map(Range::len).sum();
        if total <= stack.len() {
            let mut pos = 0;
            for range in &self.aad {
                let slice = &data[range.clone()];
                stack[pos..pos + slice.len()].copy_from_slice(slice);
                pos += slice.len();
            }
            Cow::Borrowed(&stack[..pos])
        } else {
            Cow::Owned(gather(data, &self.aad, 0))
        }
    }

    #[cfg(test)]
    pub fn aad(&self, data: &[u8]) -> Vec<u8> {
        gather(data, &self.aad, 0)
    }

    pub fn protected(&self, data: &[u8]) -> Vec<u8> {
        gather(data, &self.protected, 0)
    }

    pub fn protected_with_extra(&self, data: &[u8], extra_cap: usize) -> Vec<u8> {
        gather(data, &self.protected, extra_cap)
    }

    /// Writes `bytes` back over the protected ranges of `data`.
    pub fn write_protected(&self, data: &mut [u8], bytes: &[u8]) {
        let mut read = 0;
        for range in &self.protected {
            let len = range.len();
            data[range.clone()].copy_from_slice(&bytes[read..read + len]);
            read += len;
        }
    }
}

fn gather(data: &[u8], ranges: &[Range<usize>], extra_cap: usize) -> Vec<u8> {
    let mut out = Vec::with_capacity(ranges.iter().map(Range::len).sum::<usize>() + extra_cap);
    for range in ranges {
        out.extend_from_slice(&data[range.clone()]);
    }
    out
}

struct Obu {
    start: usize,
    obu_type: u8,
    has_extension: bool,
    size_field: Option<usize>,
    payload_start: usize,
    end: usize,
}

impl Obu {
    /// Parses the OBU at `start`; one without a size field runs to the end of `data`.
    fn parse(data: &[u8], start: usize) -> Option<Self> {
        let header = *data.get(start)?;
        if header & 0x81 != 0 {
            return None;
        }
        let has_extension = header & HAS_EXTENSION != 0;
        let header_end = start + 1 + usize::from(has_extension);
        if header_end > data.len() {
            return None;
        }
        let (size_field, payload_start, end) = if header & HAS_SIZE_FIELD != 0 {
            let (size, len) = read_leb128(&data[header_end..])?;
            let payload_start = header_end + len;
            let end = payload_start.checked_add(size)?;
            if end > data.len() {
                return None;
            }
            (Some(size), payload_start, end)
        } else {
            (None, header_end, data.len())
        };
        Some(Self {
            start,
            obu_type: (header >> 3) & 0x0F,
            has_extension,
            size_field,
            payload_start,
            end,
        })
    }
}

/// Reads a LEB128 value of at most 5 bytes; returns it with its encoded length.
fn read_leb128(data: &[u8]) -> Option<(usize, usize)> {
    let mut value = 0usize;
    for (i, &byte) in data.iter().take(5).enumerate() {
        value |= usize::from(byte & 0x7F) << (7 * i);
        if byte & 0x80 == 0 {
            return Some((value, i + 1));
        }
    }
    None
}

fn write_leb128(mut value: usize, out: &mut Vec<u8>) {
    loop {
        let byte = (value & 0x7F) as u8;
        value >>= 7;
        if value == 0 {
            out.push(byte);
            return;
        }
        out.push(byte | 0x80);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const OBU_SEQUENCE_HEADER: u8 = 1;
    const SEQUENCE_HEADER: [u8; 5] = [
        OBU_SEQUENCE_HEADER << 3 | HAS_SIZE_FIELD,
        3,
        0xA1,
        0xA2,
        0xA3,
    ];

    #[test]
    fn layout_keeps_headers_and_first_frame_byte_clear() {
        let mut data = SEQUENCE_HEADER.to_vec();
        data.extend_from_slice(&[OBU_FRAME << 3 | HAS_SIZE_FIELD, 4, 0xF0, 0xF1, 0xF2, 0xF3]);
        let layout = Layout::of(&data).unwrap();
        assert_eq!(layout.aad(&data), [0x0A, 3, 0x32, 4, 0xF0]);
        assert_eq!(
            layout.protected(&data),
            [0xA1, 0xA2, 0xA3, 0xF1, 0xF2, 0xF3]
        );
    }

    #[test]
    fn normalize_leads_with_one_temporal_delimiter_and_adds_size_fields() {
        let mut data = SEQUENCE_HEADER.to_vec();
        data.extend_from_slice(&TEMPORAL_DELIMITER);
        data.extend_from_slice(&[OBU_FRAME << 3, 0xF0, 0xF1]);
        let normalized = normalize(&data).unwrap();
        let mut expected = TEMPORAL_DELIMITER.to_vec();
        expected.extend_from_slice(&SEQUENCE_HEADER);
        expected.extend_from_slice(&[OBU_FRAME << 3 | HAS_SIZE_FIELD, 2, 0xF0, 0xF1]);
        assert_eq!(normalized, expected);
    }

    #[test]
    fn split_metadata_finds_tail_and_long_size_field() {
        let meta = Metadata {
            key_index: 0,
            iv: [7; IV_LENGTH],
            tag: [9; TAG_LEN],
        };
        let mut data = SEQUENCE_HEADER.to_vec();
        data.extend_from_slice(&meta.obu());
        let (obus, parsed) = split_metadata(&data).unwrap();
        assert_eq!(obus, SEQUENCE_HEADER);
        assert_eq!((parsed.iv, parsed.tag), (meta.iv, meta.tag));

        let mut padded = SEQUENCE_HEADER.to_vec();
        padded.extend_from_slice(&[METADATA_HEADER, 0x80 | 32, 0]);
        padded.extend_from_slice(&meta.obu()[2..]);
        let (obus, _) = split_metadata(&padded).unwrap();
        assert_eq!(obus, SEQUENCE_HEADER);
    }
}
