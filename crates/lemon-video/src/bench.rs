use std::hint::black_box;
use std::time::Instant;

use serde_json::json;

use crate::Colorimetry;
use crate::Resolution;
use crate::capture::{CpuConverter, PixelFormat, RgbImage};
use crate::frame::nv12::nv12_to_bgra;
use lemon_bench::{millis, report};

#[test]
#[ignore = "benchmark"]
fn pixel_conversion_benchmark() {
    let (w, h) = (2560u32, 1440u32);
    let mut pixels = vec![0u8; (w * h * 4) as usize];
    for (i, b) in pixels.iter_mut().enumerate() {
        *b = (i.wrapping_mul(31) & 0xff) as u8;
    }
    let image = RgbImage {
        pixels: &pixels,
        stride: w * 4,
        width: w,
        height: h,
        format: PixelFormat::Bgrx,
    };
    let mut cpu = CpuConverter::default();
    black_box(cpu.convert(&image, Resolution::P1080));
    black_box(cpu.convert(&image, Resolution::P1440));

    let t_rgb_1080 = Instant::now();
    for _ in 0..30 {
        black_box(cpu.convert(&image, Resolution::P1080).unwrap());
    }
    let rgb_to_nv12_scaled_30_ms = millis(t_rgb_1080);

    let t_rgb_1440 = Instant::now();
    for _ in 0..30 {
        black_box(cpu.convert(&image, Resolution::P1440).unwrap());
    }
    let rgb_to_nv12_1440p_30_ms = millis(t_rgb_1440);

    let y_plane = vec![120u8; (w * h) as usize];
    let uv_plane = vec![140u8; (w * (h / 2)) as usize];
    let mut bgra = vec![0u8; (w * h * 4) as usize];
    let t_nv12 = Instant::now();
    for _ in 0..30 {
        nv12_to_bgra(
            &y_plane,
            w as usize,
            &uv_plane,
            w as usize,
            &mut bgra,
            w as usize,
            h as usize,
            Colorimetry::BT709_LIMITED,
        );
        black_box(bgra[0]);
    }
    let nv12_to_bgra_1440p_30_ms = millis(t_nv12);

    report(json!({

        "rgb_to_nv12_scaled_30_ms": rgb_to_nv12_scaled_30_ms,

        "rgb_to_nv12_1440p_30_ms": rgb_to_nv12_1440p_30_ms,

        "nv12_to_bgra_1440p_30_ms": nv12_to_bgra_1440p_30_ms,

    }));
}
