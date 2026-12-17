mod api;
mod app;
mod auth;
mod components;
mod design;
mod disk_cache;
mod emoji;
mod fonts;
mod guild_roles;
mod image_lru;
mod link_rewrite;
mod lookahead;
mod markup;
mod media_player;
mod prefetch;
mod remembered;
mod runtime;
mod settings;
mod store;
#[cfg(target_os = "linux")]
mod video_surface;
mod voice;

use app::Lemon;
use gpui_kit::component::TitleBar;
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
            media_player::warm();

            // Lemon draws its own frame: the headers drag the window and the
            // window buttons sit in the top trailing corner.
            let look = settings::AppSettings::get(cx).look();
            let options = WindowOptions {
                window_min_size: Some(size(px(880.), px(560.))),
                window_decorations: Some(WindowDecorations::Client),
                window_background: design::backdrop(look),
                ..TitleBar::window_options()
            };
            open_window(options, cx, |window, cx| {
                cx.new(|cx| Lemon::new(window, cx))
            })
            .expect("Failed to open window");
        });
}
