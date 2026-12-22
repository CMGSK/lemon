use std::hint::black_box;
use std::sync::Arc;
use std::time::Instant;

use gpui_kit::http_client::{AsyncBody, HttpClient as _, Request};
use serde_json::json;

use super::{ImageClient, MemCache};
use crate::media::image_lru::ByteLru;
use crate::runtime::RUNTIME;
use lemon_bench::{millis, report};
use lemon_storage::{DiskCache, disk_cache};

#[test]
#[ignore = "benchmark"]
fn image_client_cache_benchmark() {
    let dir = tempfile::tempdir().expect("tempdir");
    let cache = DiskCache::open(dir.path().to_path_buf(), disk_cache::BUDGET).expect("cache");
    let blob = vec![0xABu8; 16 * 1024];
    let urls: Vec<String> = (0..50)
        .map(|i| format!("https://cdn.example.test/avatars/user_{i}.webp?size=80"))
        .collect();
    for url in &urls {
        let _ = cache.put(&disk_cache::cache_key(url), &blob);
    }
    let client = Arc::new(ImageClient {
        http: reqwest::Client::new(),
        cache: Some(cache),
        mem: Arc::new(MemCache::default()),
    });

    RUNTIME.block_on(async {
        for url in &urls {
            let req = Request::get(url).body(AsyncBody::empty()).unwrap();
            let resp = client.send(req).await.expect("warm hit");
            assert!(resp.status().is_success());
        }
    });

    let requests = 1_000usize;
    let t0 = Instant::now();
    RUNTIME.block_on(async {
        for i in 0..requests {
            let url = &urls[i % urls.len()];
            let req = Request::get(url).body(AsyncBody::empty()).unwrap();
            let resp = client.send(req).await.expect("cache hit");
            assert!(resp.status().is_success());
        }
    });
    let elapsed_ms = millis(t0);
    let per_req_us = (elapsed_ms * 1e3) / requests as f64;
    report(json!({
        "requests": requests,
        "total_ms": elapsed_ms,
        "per_req_us": per_req_us,
    }));
}

#[test]
#[ignore = "benchmark"]
fn mem_cache_benchmark() {
    let cache = MemCache::default();
    let blob = bytes::Bytes::from(vec![0xABu8; 1024]);
    let keys: Vec<String> = (0..16_384)
        .map(|i| format!("https://cdn.example.test/emojis/{i}.webp?size=48"))
        .collect();
    let resident = super::MEM_CACHE_BUDGET / blob.len();

    let t0 = Instant::now();
    for key in &keys {
        cache.put(key.clone(), blob.clone());
    }
    let evicting_puts = keys.len() - resident;
    let put_us = t0.elapsed().as_secs_f64() * 1e6 / keys.len() as f64;

    let hot = &keys[keys.len() - resident / 2..];
    let gets = 200_000usize;
    let t0 = Instant::now();
    for i in 0..gets {
        assert!(cache.get(&hot[i % hot.len()]).is_some());
    }
    let get_ns = t0.elapsed().as_secs_f64() * 1e9 / gets as f64;
    report(json!({
        "resident": resident,
        "evicting_puts": evicting_puts,
        "put_us": put_us,
        "get_ns": get_ns,
    }));
}

#[test]
#[ignore = "benchmark"]
fn lru_over_budget() {
    const KIB: u64 = 1024;
    let mut lru = ByteLru::<u64>::new(256 * KIB * KIB);
    for key in 0..500 {
        lru.touch(key);
        lru.set_size(key, 100 * KIB);
    }
    for key in [1000, 1001] {
        lru.touch(key);
        lru.set_size(key, 180 * KIB * KIB);
    }
    lru.evict_over_budget();
    let start = Instant::now();
    for _ in 0..600 {
        lru.touch(1000);
        lru.touch(1001);
        if lru.needs_sweep() {
            black_box(lru.evict_over_budget());
        }
    }
    report(json!({
        "lru_spin_600f_ms": millis(start),
    }));
}
