use std::cell::RefCell;
use std::rc::Rc;
use std::sync::Arc;
use std::time::Instant;

use gpui_kit::test::TestWindowExt as _;
use gpui_kit::{
    AppContext as _, Context, HeadlessAppContext, IntoElement, Render, Window, assets, init,
    platform, px, size,
};
use serde_json::json;

use super::{Lamp, stage};
use crate::auth::login::light::Light;
use lemon_bench::{millis, report};

struct StageBenchView {
    light: Rc<RefCell<Light>>,
    tick: usize,
}

impl Render for StageBenchView {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let x = 300. + (self.tick as f32) * 15.;
        let y = 240. + (self.tick as f32) * 5.;
        self.light.borrow_mut().aim((x, y), true);
        stage(Lamp::Pointer(self.light.clone()), cx)
    }
}

#[test]
#[ignore = "benchmark"]
fn login_stage_benchmark() {
    let mut cx = HeadlessAppContext::with_platform(
        platform::current_platform(true).text_system(),
        Arc::new(assets::AllAssets),
        platform::current_headless_renderer,
    );
    cx.update(|cx| {
        init(cx);
        crate::settings::AppSettings::default().install(cx);
    });
    let mut view_slot = None;
    let handle: gpui_kit::AnyWindowHandle = cx
        .open_window(size(px(1920.), px(1080.)), |window, cx| {
            let view = cx.new(|_| StageBenchView {
                light: Rc::new(RefCell::new(Light::default())),
                tick: 0,
            });
            view_slot = Some(view.clone());
            cx.new(|cx| gpui_kit::base::Root::new(view, window, cx))
        })
        .expect("open headless window")
        .into();
    let view = view_slot.unwrap();

    for i in 0..5 {
        view.update(&mut cx, |v, cx| {
            v.tick = i;
            cx.notify();
        });
        cx.update_window(handle, |_, window, cx| window.render_frame(cx))
            .expect("warmup");
    }

    let frames = 60usize;
    let t0 = Instant::now();
    for i in 0..frames {
        view.update(&mut cx, |v, cx| {
            v.tick = i + 10;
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
