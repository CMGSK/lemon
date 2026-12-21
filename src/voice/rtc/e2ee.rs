//! Pure-Rust LiveKit FrameCryptor E2EE (PBKDF2-HMAC-SHA256 + AES-128-GCM).
//!
//! Wire-compatible with LiveKit's `FrameCryptor` / `E2eeOptions(EncryptionType::Gcm)`
//! using `KeyProvider::with_shared_key(KeyProviderOptions::default(), key)`:
//! - Key derivation: PBKDF2-HMAC-SHA256, 100_000 iterations, salt `"LKFrameEncryptionKey"`, 16-byte key
//! - Layout: `[unencrypted_header][ciphertext + 16B GCM tag][12B IV][1B iv_len (12)][1B key_index (0)]`
//! - AAD: `unencrypted_header`
//! - H.264: RBSP emulation prevention (`00 00 03`) applied to everything after the header so
//!   the RTP packetizer and SFU never see accidental Annex-B start codes.
//! - AV1: livekit-client's OBU-preserving layout, see [`av1`].

mod av1;

use std::num::NonZeroU32;
use std::sync::atomic::{AtomicU32, Ordering};

use ring::aead::{AES_128_GCM, Aad, LessSafeKey, Nonce, UnboundKey};
use ring::pbkdf2::{PBKDF2_HMAC_SHA256, derive};
use ring::rand::{SecureRandom, SystemRandom};
use str0m::format::Codec;

const RATCHET_SALT: &[u8] = b"LKFrameEncryptionKey";
const PBKDF2_ITERATIONS: u32 = 100_000;
const IV_LENGTH: usize = 12;
const KEY_INDEX: u8 = 0;
const TAG_LEN: usize = 16;

pub struct FrameCryptor {
    key: LessSafeKey,
    sender_id: [u8; 8],
    send_counter: AtomicU32,
}

impl FrameCryptor {
    pub fn from_shared_key(shared_key: &[u8]) -> anyhow::Result<Self> {
        let mut derived = [0u8; 16];
        derive(
            PBKDF2_HMAC_SHA256,
            NonZeroU32::new(PBKDF2_ITERATIONS).unwrap(),
            RATCHET_SALT,
            shared_key,
            &mut derived,
        );
        let key =
            LessSafeKey::new(UnboundKey::new(&AES_128_GCM, &derived).expect("16-byte AES-128 key"));
        let mut sender_id = [0; 8];
        SystemRandom::new()
            .fill(&mut sender_id)
            .map_err(|_| anyhow::anyhow!("could not initialize media nonce"))?;
        Ok(Self {
            key,
            sender_id,
            send_counter: AtomicU32::new(0),
        })
    }

    pub fn encrypt(&self, codec: Codec, _rtp_ts: u32, frame: &[u8]) -> Option<Vec<u8>> {
        if frame.is_empty() {
            return None;
        }
        if codec == Codec::Av1 {
            return self.encrypt_av1(frame);
        }
        let unencrypted_len = unencrypted_prefix_len(codec, frame)?;
        if unencrypted_len >= frame.len() {
            // Parameter-set-only H.264 frame (SPS/PPS without slice): pass through untouched.
            return Some(frame.to_vec());
        }
        let header = &frame[..unencrypted_len];
        let iv = self.next_iv()?;
        let trailer_len = TAG_LEN + IV_LENGTH + 2;

        // Encrypt in-place in a single output buffer. For H.264, >97% of
        // AES-GCM ciphertexts contain zero `00 00 {00..=03}` sequences and
        // return this buffer directly with zero second allocation or memcpy.
        let mut out = Vec::with_capacity(frame.len() + trailer_len + 8);
        out.extend_from_slice(frame);
        let tag = self
            .key
            .seal_in_place_separate_tag(
                Nonce::assume_unique_for_key(iv),
                Aad::from(header),
                &mut out[unencrypted_len..],
            )
            .ok()?;
        out.extend_from_slice(tag.as_ref());
        out.extend_from_slice(&iv);
        out.push(IV_LENGTH as u8);
        out.push(KEY_INDEX);

        if codec == Codec::H264
            && let Some(rel_pos) = find_first_rbsp_escape(&out[unencrypted_len..])
        {
            let split = unencrypted_len + rel_pos;
            let tail_len = out.len() - split;
            // In >98% of frames the only `00 00 {00..=03}` is inside the
            // 14-byte IV trailer at the very end; escape that tiny tail in
            // place without allocating or copying the whole video frame.
            if tail_len <= 64 {
                let mut stack = [0u8; 64];
                stack[..tail_len].copy_from_slice(&out[split..]);
                out.truncate(split);
                write_rbsp(&stack[..tail_len], &mut out);
            } else {
                let tail = out.split_off(split);
                write_rbsp(&tail, &mut out);
            }
        }
        Some(out)
    }

    pub fn decrypt(&self, codec: Codec, frame: &[u8]) -> Option<Vec<u8>> {
        if codec == Codec::Av1
            && let Some((obus, meta)) = av1::split_metadata(frame)
        {
            return self.decrypt_av1(obus, &meta);
        }
        let unencrypted_len = unencrypted_prefix_len(codec, frame)?;
        if unencrypted_len >= frame.len() {
            return None;
        }
        let header = &frame[..unencrypted_len];

        let mut out = Vec::with_capacity(frame.len());
        out.extend_from_slice(header);
        let encrypted_tail = &frame[unencrypted_len..];
        if codec == Codec::H264 {
            remove_rbsp_into(encrypted_tail, &mut out);
        } else {
            out.extend_from_slice(encrypted_tail);
        }

        let tail = &out[unencrypted_len..];
        let [.., iv_len, key_index] = *tail else {
            return None;
        };
        let iv_len = iv_len as usize;
        if key_index != KEY_INDEX || iv_len != IV_LENGTH || tail.len() < iv_len + 2 + TAG_LEN {
            return None;
        }
        let trailer_start = out.len() - iv_len - 2;
        let tag_start = trailer_start - TAG_LEN;
        let mut iv = [0u8; IV_LENGTH];
        iv.copy_from_slice(&out[trailer_start..trailer_start + IV_LENGTH]);

        self.key
            .open_in_place(
                Nonce::assume_unique_for_key(iv),
                Aad::from(header),
                &mut out[unencrypted_len..trailer_start],
            )
            .ok()?;
        out.truncate(tag_start);
        Some(out)
    }

    fn encrypt_av1(&self, frame: &[u8]) -> Option<Vec<u8>> {
        let mut out = av1::normalize(frame)?;
        let layout = av1::Layout::of(&out)?;
        let iv = self.next_iv()?;
        let mut aad_stack = [0u8; 64];
        let aad = layout.aad_buf(&out, &mut aad_stack);
        let tag = match layout.single_protected() {
            Some(range) => self
                .key
                .seal_in_place_separate_tag(
                    Nonce::assume_unique_for_key(iv),
                    Aad::from(aad.as_ref()),
                    &mut out[range],
                )
                .ok()?,
            None => {
                let mut protected = layout.protected(&out);
                let tag = self
                    .key
                    .seal_in_place_separate_tag(
                        Nonce::assume_unique_for_key(iv),
                        Aad::from(aad.as_ref()),
                        &mut protected,
                    )
                    .ok()?;
                layout.write_protected(&mut out, &protected);
                tag
            }
        };
        let meta = av1::Metadata {
            key_index: KEY_INDEX,
            iv,
            tag: tag.as_ref().try_into().ok()?,
        };
        out.extend_from_slice(&meta.obu());
        Some(out)
    }

    fn decrypt_av1(&self, obus: &[u8], meta: &av1::Metadata) -> Option<Vec<u8>> {
        if meta.key_index != KEY_INDEX {
            return None;
        }
        let mut out = av1::with_temporal_delimiter_owned(obus);
        let layout = av1::Layout::of(&out)?;
        let mut aad_stack = [0u8; 64];
        let aad = layout.aad_buf(&out, &mut aad_stack);
        match layout.single_protected() {
            Some(range) if range.end == out.len() => {
                out.extend_from_slice(&meta.tag);
                self.key
                    .open_in_place(
                        Nonce::assume_unique_for_key(meta.iv),
                        Aad::from(aad.as_ref()),
                        &mut out[range.start..],
                    )
                    .ok()?;
                out.truncate(range.end);
            }
            Some(range) => {
                let mut buf = Vec::with_capacity(range.len() + TAG_LEN);
                buf.extend_from_slice(&out[range.clone()]);
                buf.extend_from_slice(&meta.tag);
                let plain = self
                    .key
                    .open_in_place(
                        Nonce::assume_unique_for_key(meta.iv),
                        Aad::from(aad.as_ref()),
                        &mut buf,
                    )
                    .ok()?;
                out[range].copy_from_slice(plain);
            }
            None => {
                let mut protected = layout.protected_with_extra(&out, TAG_LEN);
                protected.extend_from_slice(&meta.tag);
                let plain = self
                    .key
                    .open_in_place(
                        Nonce::assume_unique_for_key(meta.iv),
                        Aad::from(aad.as_ref()),
                        &mut protected,
                    )
                    .ok()?;
                layout.write_protected(&mut out, plain);
            }
        }
        Some(out)
    }

    // LiveKit transmits the full IV. Scope the counter to a random sender session
    // and fail closed at exhaustion, even across RTP clock resets and parallel tracks.
    fn next_iv(&self) -> Option<[u8; IV_LENGTH]> {
        let n = self
            .send_counter
            .try_update(Ordering::Relaxed, Ordering::Relaxed, |n| n.checked_add(1))
            .ok()?;
        let mut iv = [0; IV_LENGTH];
        iv[..8].copy_from_slice(&self.sender_id);
        iv[8..].copy_from_slice(&n.to_be_bytes());
        Some(iv)
    }
}

/// Number of leading bytes left unencrypted per LiveKit FrameCryptor rules.
fn unencrypted_prefix_len(codec: Codec, data: &[u8]) -> Option<usize> {
    match codec {
        Codec::Opus => Some(1.min(data.len())),
        Codec::H264 => {
            // Find the first VCL NAL unit (type 1 = non-IDR slice, type 5 = IDR slice)
            // and leave everything up through its NAL header + 1 byte unencrypted.
            let mut i = 0;
            while i + 4 <= data.len() {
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
                if nal_idx < data.len() {
                    let nal_type = data[nal_idx] & 0x1F;
                    if nal_type == 1 || nal_type == 5 {
                        return Some((nal_idx + 2).min(data.len()));
                    }
                }
                i = nal_idx;
            }
            Some(data.len())
        }
        Codec::Vp8 => {
            // Bit 0 == 0 means keyframe (10-byte uncompressed header), else delta (3 bytes).
            let is_keyframe = (data.first()? & 0x01) == 0;
            Some(if is_keyframe { 10 } else { 3 }.min(data.len()))
        }
        Codec::Vp9 | Codec::Av1 => Some(0),
        _ => Some(0),
    }
}

#[inline(always)]
fn has_zero_byte(w: u64) -> bool {
    (w.wrapping_sub(0x0101_0101_0101_0101) & !w & 0x8080_8080_8080_8080) != 0
}

/// Fast SWAR scan: returns the start index of the first `00 00 {00..=03}`
/// sequence in `data`, skipping 8 non-zero bytes per iteration.
#[inline]
fn find_first_rbsp_escape(data: &[u8]) -> Option<usize> {
    let mut i = 0;
    let len = data.len();
    while i + 2 < len {
        if i + 8 <= len {
            let w = u64::from_ne_bytes(data[i..i + 8].try_into().unwrap());
            if !has_zero_byte(w) {
                i += 8;
                continue;
            }
        }
        if data[i] == 0x00 && data[i + 1] == 0x00 && data[i + 2] <= 0x03 {
            return Some(i);
        }
        i += 1;
    }
    None
}

/// Inserts H.264 emulation prevention byte `0x03` after `0x00 0x00` before `0x00..=0x03`,
/// skipping 8 non-zero bytes at a time via SWAR and copying unmodified runs in bulk.
fn write_rbsp(src: &[u8], dst: &mut Vec<u8>) {
    let mut zeros = 0u8;
    let mut run_start = 0;
    let mut i = 0;
    let len = src.len();
    while i < len {
        if zeros == 0 && i + 8 <= len {
            let w = u64::from_ne_bytes(src[i..i + 8].try_into().unwrap());
            if !has_zero_byte(w) {
                i += 8;
                continue;
            }
        }
        let b = src[i];
        if zeros >= 2 && b <= 0x03 {
            dst.extend_from_slice(&src[run_start..i]);
            dst.push(0x03);
            run_start = i;
            zeros = 0;
        }
        if b == 0x00 {
            zeros = zeros.saturating_add(1);
        } else {
            zeros = 0;
        }
        i += 1;
    }
    dst.extend_from_slice(&src[run_start..]);
}

/// Strips H.264 emulation prevention byte `0x03` following `0x00 0x00`,
/// skipping 8 non-zero bytes at a time via SWAR and copying unmodified runs in bulk.
fn remove_rbsp_into(src: &[u8], dst: &mut Vec<u8>) {
    let mut zeros = 0u8;
    let mut run_start = 0;
    let mut i = 0;
    let len = src.len();
    while i < len {
        if zeros == 0 && i + 8 <= len {
            let w = u64::from_ne_bytes(src[i..i + 8].try_into().unwrap());
            if !has_zero_byte(w) {
                i += 8;
                continue;
            }
        }
        let b = src[i];
        if zeros >= 2 && b == 0x03 {
            dst.extend_from_slice(&src[run_start..i]);
            run_start = i + 1;
            zeros = 0;
            i += 1;
            continue;
        }
        if b == 0x00 {
            zeros = zeros.saturating_add(1);
        } else {
            zeros = 0;
        }
        i += 1;
    }
    dst.extend_from_slice(&src[run_start..]);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rejects_tampering_and_counter_wrap() {
        let c = FrameCryptor::from_shared_key(b"test").unwrap();
        let data = [0xfc, 2, 3];
        let first = c.encrypt(Codec::Opus, 0, &data).unwrap();
        assert_ne!(first, c.encrypt(Codec::Opus, 0, &data).unwrap());
        for i in 0..first.len() {
            let mut changed = first.clone();
            changed[i] ^= 1;
            assert!(c.decrypt(Codec::Opus, &changed).is_none());
        }
        c.send_counter.store(u32::MAX, Ordering::Relaxed);
        assert!(c.encrypt(Codec::Opus, 1, &data).is_none());
    }

    // livekit-client 2.26.3 FrameCryptor, shared key with default PBKDF2
    // options and makeIV fixed to 010203040506070800000000 for reproducibility.
    #[test]
    fn matches_livekit_client_in_both_directions() {
        for (codec, plain, encrypted) in [
            (
                Codec::Opus,
                "fc0102030405060708",
                "fcd6cf058834b08648088829e9ff3eb731a26bf2f185d172530102030405060708000000000c00",
            ),
            (
                Codec::Vp8,
                "0002030405060708090a0b0c0d0e0f",
                "0002030405060708090adcc10b823e6aabe77dc28a3a1038a4de0286626dfa0102030405060708000000000c00",
            ),
            (
                Codec::Vp9,
                "800102030405060708",
                "57cc048f35b38747e999bb2c459c805a40934fb75ea5b5d58f0102030405060708000000000c00",
            ),
            (
                Codec::H264,
                "000000016742e01f0000000165888400123456789a",
                "000000016742e01f00000001658853cd14b867ce1bc684b4721f56fa2f7f9bd84c252cf8c8010203040506070800000300000c00",
            ),
        ] {
            let mut c = FrameCryptor::from_shared_key(b"super-secret-room-key").unwrap();
            c.sender_id = [1, 2, 3, 4, 5, 6, 7, 8];
            let plain = unhex(plain);
            let encrypted = unhex(encrypted);
            assert_eq!(c.decrypt(codec, &encrypted).unwrap(), plain, "{codec:?}");
            assert_eq!(c.encrypt(codec, 0, &plain).unwrap(), encrypted, "{codec:?}");
            assert!(c.decrypt(codec, &[]).is_none());
        }
    }

    fn unhex(s: &str) -> Vec<u8> {
        (0..s.len())
            .step_by(2)
            .map(|i| u8::from_str_radix(&s[i..i + 2], 16).unwrap())
            .collect()
    }

    /// A temporal delimiter, sequence header and frame encrypted by livekit-client's
    /// `av1Utils.ts` (Fluxer desktop), received without the delimiter the packetizer dropped.
    #[test]
    fn av1_decrypts_livekit_client_frames() {
        let cryptor = FrameCryptor::from_shared_key(b"super-secret-room-key").unwrap();
        let plain = unhex("12000a0b00000042abbfc371abe601320c1000112233445566778899aa");
        let received = unhex(
            "0a0be532cbe4ea36e090945895320c10b08c4829c7e925f927c7852a204c4b01000011223344556677\
             8899aabb197a49eeed497c083d5622465e2faa7e",
        );
        assert_eq!(cryptor.decrypt(Codec::Av1, &received).unwrap(), plain);
    }

    #[test]
    fn opus_h264_av1_encrypt_decrypt_roundtrip() {
        let cryptor = FrameCryptor::from_shared_key(b"super-secret-room-key").unwrap();

        // Opus: first TOC byte stays unencrypted.
        let opus = vec![0xFC, 1, 2, 3, 4, 5, 6, 7, 8];
        let enc = cryptor.encrypt(Codec::Opus, 960, &opus).unwrap();
        assert_eq!(enc[0], opus[0]);
        assert_ne!(&enc[1..opus.len()], &opus[1..]);
        assert_eq!(cryptor.decrypt(Codec::Opus, &enc).unwrap(), opus);

        // H.264 Annex-B with SPS + IDR slice containing 0x00 0x00 0x01 patterns.
        let mut h264 = vec![
            0x00, 0x00, 0x00, 0x01, 0x67, 0x42, 0xe0, 0x1f, // SPS
            0x00, 0x00, 0x00, 0x01, 0x65, 0x88, // IDR NAL + 1st byte
        ];
        h264.extend_from_slice(&[0x00, 0x00, 0x01, 0x00, 0x00, 0x00, 0x03, 0xaa, 0xbb]);
        let enc_h264 = cryptor.encrypt(Codec::H264, 3000, &h264).unwrap();
        assert_eq!(&enc_h264[..14], &h264[..14]);
        // Ensure no accidental 00 00 01 start code in encrypted slice body.
        let encrypted_body = &enc_h264[14..enc_h264.len() - IV_LENGTH - 2];
        assert!(!encrypted_body.windows(3).any(|w| w == [0, 0, 1]));
        assert_eq!(cryptor.decrypt(Codec::H264, &enc_h264).unwrap(), h264);

        // AV1: temporal delimiter + sequence header + frame. OBU headers and the first frame
        // byte stay clear, and decrypt accepts the frame without the delimiter the packetizer drops.
        let av1 = [
            0x12, 0x00, 0x0a, 0x03, 0xa1, 0xa2, 0xa3, 0x32, 0x03, 0xf0, 0xf1, 0xf2,
        ];
        let enc_av1 = cryptor.encrypt(Codec::Av1, 6000, &av1).unwrap();
        assert_eq!(&enc_av1[..4], [0x12, 0x00, 0x0a, 0x03]);
        assert_eq!(&enc_av1[7..10], [0x32, 0x03, 0xf0]);
        assert_ne!(&enc_av1[10..12], [0xf1, 0xf2]);
        assert_eq!(cryptor.decrypt(Codec::Av1, &enc_av1).unwrap(), av1);
        assert_eq!(cryptor.decrypt(Codec::Av1, &enc_av1[2..]).unwrap(), av1);
    }
}

#[cfg(test)]
mod bench {
    use std::hint::black_box;
    use std::time::Instant;

    use str0m::format::Codec;

    use super::FrameCryptor;

    /// Encrypts and decrypts 1,000 64 KiB frames per codec.
    #[test]
    #[ignore]
    fn e2ee_benchmark() {
        let cryptor = FrameCryptor::from_shared_key(b"benchmark-room-secret-key").unwrap();

        let mut h264 = vec![0u8; 64 * 1024];
        h264[..6].copy_from_slice(&[0, 0, 0, 1, 0x65, 0x88]);
        for (i, b) in h264[6..].iter_mut().enumerate() {
            *b = ((i * 37 + 13) & 0xff) as u8;
        }
        let t_h264 = Instant::now();
        for i in 0..1_000u32 {
            let enc = cryptor.encrypt(Codec::H264, i * 1500, &h264).unwrap();
            let dec = cryptor.decrypt(Codec::H264, &enc).unwrap();
            black_box(dec.len());
        }
        let e2ee_h264_1k_ms = t_h264.elapsed().as_secs_f64() * 1e3;

        let payload_len = 64 * 1024usize;
        let mut av1 = Vec::with_capacity(payload_len + 8);
        av1.push((6u8 << 3) | 0x02);
        av1.extend_from_slice(&[0x80, 0x80, 0x04]);
        for i in 0..payload_len {
            av1.push(((i * 53 + 7) & 0xff) as u8);
        }
        let t_av1 = Instant::now();
        for i in 0..1_000u32 {
            let enc = cryptor.encrypt(Codec::Av1, i * 1500, &av1).unwrap();
            let dec = cryptor.decrypt(Codec::Av1, &enc).unwrap();
            black_box(dec.len());
        }
        let e2ee_av1_1k_ms = t_av1.elapsed().as_secs_f64() * 1e3;

        println!(
            "BENCH {{\"e2ee_h264_1k_ms\":{e2ee_h264_1k_ms:.3},\"e2ee_av1_1k_ms\":{e2ee_av1_1k_ms:.3}}}"
        );
    }
}
