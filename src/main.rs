mod api;
mod app;
mod auth;
mod components;
mod disk_cache;
mod emoji;
mod fonts;
mod image_lru;
mod runtime;
mod store;
mod voice;

use app::Lemon;
use gpui_kit::*;

fn main() {
    application()
        .with_assets(assets::AllAssets)
        .with_http_client(runtime::ImageClient::new())
        .run(|cx| {
            init(cx);
            emoji::init(cx);
            components::theme_toggle::init(cx);
            fonts::init(cx);

            open_window(WindowOptions::default(), cx, |window, cx| {
                cx.new(|cx| Lemon::new(window, cx))
            })
            .expect("Failed to open window");
        });
}
