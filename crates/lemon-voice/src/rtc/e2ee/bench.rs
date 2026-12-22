use std::hint::black_box;
use std::time::Instant;

use serde_json::json;
use str0m::format::Codec;

use super::FrameCryptor;
use lemon_bench::{millis, report};

#[test]
#[ignore = "benchmark"]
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
    let e2ee_h264_1k_ms = millis(t_h264);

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
    let e2ee_av1_1k_ms = millis(t_av1);

    report(json!({

        "e2ee_h264_1k_ms": e2ee_h264_1k_ms,

        "e2ee_av1_1k_ms": e2ee_av1_1k_ms,

    }));
}
