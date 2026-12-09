mod animation;
mod api;
mod app;
mod auth;
mod components;
mod disk_cache;
mod emoji;
mod fonts;
mod guild_roles;
mod image_lru;
mod link_rewrite;
mod markup;
mod media_player;
mod runtime;
mod settings;
mod store;
#[cfg(target_os = "linux")]
mod video_surface;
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
            settings::AppSettings::init(cx);
            fonts::init(cx);
            media_player::available();

            open_window(WindowOptions::default(), cx, |window, cx| {
                cx.new(|cx| Lemon::new(window, cx))
            })
            .expect("Failed to open window");
        });
}
