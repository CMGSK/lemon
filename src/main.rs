mod app;
mod auth;
mod call;
mod channel_list;
mod chat;
mod community_settings;
mod context_menu;
mod emoji;
mod files;
mod friends;
mod lemonade;
mod media;
mod members;
mod prefetch;
mod runtime;
mod settings;
mod shell;
#[cfg(test)]
mod startup_bench;
mod stream;
mod widgets;

use app::Lemon;
use gpui_kit::component::TitleBar;
use gpui_kit::*;

fn main() {
    // glibc raises this threshold as we scroll and then keeps freed images.
    #[cfg(all(target_os = "linux", target_env = "gnu"))]
    if std::env::var_os("MALLOC_MMAP_THRESHOLD_").is_none()
        && !std::env::var("GLIBC_TUNABLES")
            .is_ok_and(|s| s.contains("glibc.malloc.mmap_threshold="))
    {
        // SAFETY: a supported parameter, set before any thread starts.
        unsafe { libc::mallopt(libc::M_MMAP_THRESHOLD, 128 * 1024) };
    }

    application()
        .with_assets(assets::AllAssets)
        .with_http_client(media::image_client::ImageClient::new())
        .run(|cx| {
            init(cx);
            settings::AppSettings::init(cx);
            lemon_theme::fonts::init(cx);

            let look = settings::AppSettings::get(cx).look();
            let options = WindowOptions {
                window_min_size: Some(size(px(880.), px(560.))),
                window_decorations: Some(WindowDecorations::Client),
                window_background: lemon_theme::backdrop(look),
                ..TitleBar::window_options()
            };
            cx.open_window(options, |window, cx| {
                window
                    .observe_window_appearance(|window, cx| {
                        settings::AppSettings::follow_system(cx, window.appearance());
                    })
                    .detach();
                let lemon = cx.new(|cx| Lemon::new(window, cx));
                cx.new(|cx| base::Root::new(lemon, window, cx).bg(transparent_black()))
            })
            .detach_and_log_err(cx);
        });
}
