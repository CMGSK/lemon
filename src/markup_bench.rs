//! Release benchmark for PR 9: linear-time markup/link parser, Timeline O(1)
//! prepend, monomorphized 1440p RGB->NV12 & 2x2 NV12->BGRA, and ImageLru
//! over-budget sweep spin.

use std::hint::black_box;
use std::time::Instant;

use serde_json::json;

use crate::components::chat::bench_prepend_pages;
use crate::image_lru::ByteLru;
use crate::voice::{Colorimetry, CpuConverter, PixelFormat, Resolution, RgbImage, nv12_to_bgra};
use fluxer_client::Media;
use fluxer_model::Message;
use lemon_components::markup::{inline, link};

#[test]
fn adversarial_markup_stays_linear_and_matches_semantics() {
    // Unmatched word-internal underscores (`_a_a_a...`), unclosed `[` brackets,
    // and trailing `)` URLs must complete in O(N) with zero spans.
    let underscores = format!(" {}", "_a".repeat(500));
    let rich = inline(&underscores);
    assert_eq!(rich.text, underscores);
    assert!(rich.spans.is_empty());

    let brackets = "[a ".repeat(500);
    let rich = inline(&brackets);
    assert_eq!(rich.text, brackets);
    assert!(rich.spans.is_empty());

    let url = format!("https://example.com/{}", ")".repeat(2000));
    assert_eq!(link::bare(&url, None), Some("https://example.com/".len()));
}

#[test]
#[ignore]
fn markup_and_video_benchmark() {
    // 1. Adversarial markup + URL paren stripping (O(N^2) -> O(N))
    let adv_underscores = format!(" {}", "_a".repeat(800));
    let adv_brackets = "[a ".repeat(800);
    let adv_url = format!("https://example.com/path/{}", ")".repeat(1500));
    let t_markup = Instant::now();
    for _ in 0..5 {
        black_box(inline(&adv_underscores));
        black_box(inline(&adv_brackets));
        black_box(link::bare(&adv_url, None));
    }
    let markup_adv_ms = t_markup.elapsed().as_secs_f64() * 1e3;

    // 2. Timeline prepend: 100 scrollback pages x 50 messages = 5,000 messages,
    //    newest page first as scrolling back fetches them.
    let media = Media::new("https://media.example.test");
    let pages: Vec<Vec<Message>> = (0..100usize)
        .rev()
        .map(|p| {
            (0..50usize)
                .map(|m| {
                    let id = p * 50 + m;
                    serde_json::from_value(json!({
                        "id": format!("{id}"),
                        "channel_id": "10",
                        "type": 0,
                        "content": format!("Hello world message #{id}"),
                        "timestamp": "2026-01-01T12:00:00Z",
                        "author": { "id": "1", "username": "alice" },
                        "mentions": [],
                        "attachments": [],
                        "embeds": []
                    }))
                    .unwrap()
                })
                .collect()
        })
        .collect();
    let t_tl = Instant::now();
    assert_eq!(black_box(bench_prepend_pages(pages, &media)), 5_000);
    let timeline_prepend_5k_ms = t_tl.elapsed().as_secs_f64() * 1e3;

    // 3. 1440p RGB -> NV12 (30 scaled to 1080p + 30 unscaled 1440p)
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

    // 4. 1440p NV12 -> BGRA (30 frames)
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

    // 5. ImageLru over-budget spin: 500 cached images, 2 visible oversized GIFs
    //    exceeding 256 MiB budget, rendered for 600 frames.
    let mut lru = ByteLru::<u64>::new(256 * 1024 * 1024);
    for k in 0..500u64 {
        lru.touch(k);
        lru.set_size(k, 100 * 1024);
    }
    lru.touch(1000);
    lru.set_size(1000, 180 * 1024 * 1024);
    lru.touch(1001);
    lru.set_size(1001, 180 * 1024 * 1024);
    lru.evict_over_budget(); // establishes baseline after first frame
    let t_lru = Instant::now();
    for _ in 0..600 {
        lru.touch(1000);
        lru.touch(1001);
        if lru.needs_sweep() {
            black_box(lru.evict_over_budget());
        }
    }
    let lru_spin_600f_ms = t_lru.elapsed().as_secs_f64() * 1e3;

    println!(
        "BENCH {{\"markup_adv_ms\":{:.3},\"timeline_prepend_5k_ms\":{:.3},\"rgb_to_nv12_scaled_30_ms\":{:.3},\"rgb_to_nv12_1440p_30_ms\":{:.3},\"nv12_to_bgra_1440p_30_ms\":{:.3},\"lru_spin_600f_ms\":{:.3}}}",
        markup_adv_ms,
        timeline_prepend_5k_ms,
        rgb_to_nv12_scaled_30_ms,
        rgb_to_nv12_1440p_30_ms,
        nv12_to_bgra_1440p_30_ms,
        lru_spin_600f_ms,
    );
}
