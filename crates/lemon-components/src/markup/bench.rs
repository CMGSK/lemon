use std::hint::black_box;
use std::time::Instant;

use serde_json::json;

use super::{inline, link};
use lemon_bench::{millis, report};

#[test]
#[ignore = "benchmark"]
fn hostile_markdown() {
    let underscores = format!(" {}", "_a".repeat(800));
    let brackets = "[a ".repeat(800);
    let url = format!("https://example.com/path/{}", ")".repeat(1500));
    let start = Instant::now();
    for _ in 0..5 {
        black_box(inline(&underscores));
        black_box(inline(&brackets));
        black_box(link::bare(&url, None));
    }
    report(json!({ "markup_adv_ms": millis(start) }));
}
