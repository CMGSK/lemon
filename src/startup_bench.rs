//! Cold startup: opening and reading the media cache, loading fonts and
//! finding the emoji font.

use std::hint::black_box;
use std::sync::Arc;
use std::time::Instant;

use gpui_kit::{HeadlessAppContext, assets, init, platform};
use serde_json::json;

use lemon_storage::DiskCache;
use lemon_storage::disk_cache::BUDGET;

#[test]
#[ignore = "benchmark: measures DiskCache startup/read throughput, fonts::init, and EmojiFont::find"]
fn cold_startup_benchmark() {
    let dir = tempfile::tempdir().unwrap();
    let file_count = 5_000usize;
    let payload = [42u8; 256];
    let keys: Vec<String> = (0..file_count)
        .map(|i| format!("https://media.fluxer.app/avatars/{i}/hash.webp?size=64"))
        .collect();

    // Populate 5,000 cache entries, then write each again, before timing
    // startup open + reads.
    let (put_5k_ms, rewrite_5k_ms) = {
        let seed = DiskCache::open(dir.path().into(), BUDGET).unwrap();
        let t_put = Instant::now();
        for key in &keys {
            seed.put(key, &payload).unwrap();
        }
        let put_5k_ms = t_put.elapsed().as_secs_f64() * 1e3;
        let t_rewrite = Instant::now();
        for key in &keys {
            seed.put(key, &payload).unwrap();
        }
        (put_5k_ms, t_rewrite.elapsed().as_secs_f64() * 1e3)
    };

    // 1. Main-thread startup open latency (5,000 files on disk)
    let t_open = Instant::now();
    let cache = DiskCache::open_in_background(dir.path().into(), BUDGET).unwrap();
    let open_ms = t_open.elapsed().as_secs_f64() * 1e3;

    // 2. 5,000 cache hit reads
    let t_get = Instant::now();
    for key in &keys {
        let bytes = cache.get(black_box(key)).expect("cache hit");
        black_box(bytes);
    }
    let get_5k_ms = t_get.elapsed().as_secs_f64() * 1e3;

    // 3. `fonts::init(cx)` main-thread blocking latency
    let mut cx = HeadlessAppContext::with_platform(
        platform::current_platform(true).text_system(),
        Arc::new(assets::AllAssets),
        platform::current_headless_renderer,
    );
    cx.update(init);
    let t_fonts = Instant::now();
    cx.update(lemon_theme::fonts::init);
    let fonts_init_ms = t_fonts.elapsed().as_secs_f64() * 1e3;

    // 4. `EmojiFont::find()` latency
    let t_emoji_font = Instant::now();
    let found = lemon_components::emoji::EmojiFont::find().is_some();
    let emoji_font_ms = t_emoji_font.elapsed().as_secs_f64() * 1e3;

    let report = json!({
        "files": file_count,
        "disk_cache_open_ms": (open_ms * 1000.0).round() / 1000.0,
        "disk_cache_get_5k_ms": (get_5k_ms * 100.0).round() / 100.0,
        "disk_cache_put_5k_ms": (put_5k_ms * 100.0).round() / 100.0,
        "disk_cache_rewrite_5k_ms": (rewrite_5k_ms * 100.0).round() / 100.0,
        "fonts_init_ms": (fonts_init_ms * 100.0).round() / 100.0,
        "emoji_font_found": found,
        "emoji_font_find_ms": (emoji_font_ms * 100.0).round() / 100.0,
    });
    println!("BENCH {report}");
}
