mod api;
mod app;
mod components;
mod runtime;

use app::Lemon;
use gpui_kit::*;

fn main() {
    application().with_assets(assets::AllAssets).run(|cx| {
        init(cx);

        open_window(WindowOptions::default(), cx, |window, cx| {
            cx.new(|cx| Lemon::new(window, cx))
        })
        .expect("Failed to open window");
    });
}
