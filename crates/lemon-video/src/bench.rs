//! Release benchmark for the CPU pixel paths: 1440p RGB to NV12, scaled and
//! unscaled, and 1440p NV12 to BGRA. `bench/markup_video.sh` runs it.

use std::hint::black_box;
use std::time::Instant;

use crate::Colorimetry;
use crate::Resolution;
use crate::nv12_frame::nv12_to_bgra;
use crate::screen_capture::{CpuConverter, PixelFormat, RgbImage};

#[test]
#[ignore]
fn pixel_conversion_benchmark() {
    // 1440p RGB -> NV12 (30 scaled to 1080p + 30 unscaled 1440p)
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
    let rgb_to_nv12_scaled_30_ms = t_rgb_1080.elapsed().as_secs_f64() * 1e3;

    let t_rgb_1440 = Instant::now();
    for _ in 0..30 {
        black_box(cpu.convert(&image, Resolution::P1440).unwrap());
    }
    let rgb_to_nv12_1440p_30_ms = t_rgb_1440.elapsed().as_secs_f64() * 1e3;

    // 1440p NV12 -> BGRA (30 frames)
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
    let nv12_to_bgra_1440p_30_ms = t_nv12.elapsed().as_secs_f64() * 1e3;

    println!(
        "BENCH {{\"rgb_to_nv12_scaled_30_ms\":{rgb_to_nv12_scaled_30_ms:.3},\"rgb_to_nv12_1440p_30_ms\":{rgb_to_nv12_1440p_30_ms:.3},\"nv12_to_bgra_1440p_30_ms\":{nv12_to_bgra_1440p_30_ms:.3}}}"
    );
}
