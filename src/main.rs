mod api;
mod components;
use components::sidebar::ServerSidebar;
use gpui_kit::*;

fn main() {
    application().with_assets(assets::Assets).run(|cx| {
        init(cx);

        open_window(WindowOptions::default(), cx, |_, cx| {
            cx.new(|_| ServerSidebar)
        })
        .expect("Failed to open window");
    });
}
