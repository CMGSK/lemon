use std::cell::RefCell;
use std::rc::Rc;
use std::sync::Arc;
use std::time::Instant;

use gpui_kit::test::TestWindowExt as _;
use gpui_kit::{
    AppContext as _, Context, HeadlessAppContext, IntoElement, Render, Task, Window, assets, init,
    platform, px, size,
};
use serde_json::json;
use tokio::sync::watch;

use super::{Display, FallbackState, Images};
use lemon_bench::{millis, report};
use lemon_video::Nv12Frame;

struct FallbackBenchView {
    current: Option<Arc<Nv12Frame>>,
    display: Display,
}

impl Render for FallbackBenchView {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        match &mut self.display {
            Display::Images(images) => images.render_planes(self.current.clone()),
            #[cfg(target_os = "linux")]
            Display::Surface(_) => unreachable!(),
        }
    }
}

#[test]
#[ignore = "benchmark"]
fn stream_video_fallback_benchmark() {
    let mut cx = HeadlessAppContext::with_platform(
        platform::current_platform(true).text_system(),
        Arc::new(assets::AllAssets),
        platform::current_headless_renderer,
    );
    cx.update(|cx| {
        init(cx);
        crate::settings::AppSettings::default().install(cx);
    });
    let (_tx, rx) = watch::channel(None);
    let mut view_slot = None;
    let handle: gpui_kit::AnyWindowHandle = cx
        .open_window(size(px(1920.), px(1080.)), |window, cx| {
            let view = cx.new(|_| FallbackBenchView {
                current: None,
                display: Display::Images(Images {
                    frames: rx,
                    state: Rc::new(RefCell::new(FallbackState::new())),
                    _redraw: Task::ready(()),
                }),
            });
            view_slot = Some(view.clone());
            cx.new(|cx| gpui_kit::base::Root::new(view, window, cx))
        })
        .expect("open headless window")
        .into();
    let view = view_slot.unwrap();

    let (w, h) = (1920u32, 1080u32);
    let pool: Vec<Arc<Nv12Frame>> = (0..4)
        .map(|i| {
            let y = vec![(32 + i * 40) as u8; (w * h) as usize];
            let uv = vec![128u8; (w * h / 2) as usize];
            Arc::new(Nv12Frame::from_cpu_nv12(w, h, y, w, uv, w))
        })
        .collect();

    for i in 0..5 {
        view.update(&mut cx, |v, cx| {
            v.current = Some(pool[i % pool.len()].clone());
            cx.notify();
        });
        cx.update_window(handle, |_, window, cx| window.render_frame(cx))
            .expect("warmup");
    }

    let frames = 60usize;
    let t0 = Instant::now();
    for i in 0..frames {
        view.update(&mut cx, |v, cx| {
            v.current = Some(pool[i % pool.len()].clone());
            cx.notify();
        });
        cx.update_window(handle, |_, window, cx| window.render_frame(cx))
            .expect("frame");
    }
    let elapsed_ms = millis(t0);
    let per_frame_ms = elapsed_ms / frames as f64;
    report(json!({
        "frames": frames,
        "total_ms": elapsed_ms,
        "per_frame_ms": per_frame_ms,
    }));
}
