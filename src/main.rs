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
mod logging;
mod lookahead;
mod markup;
mod media_player;
mod member_directory;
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

fn main() -> anyhow::Result<()> {
    let log_override = logging::launch_level(std::env::args_os().skip(1))?;
    // Keep large, short-lived image buffers independently releasable. glibc
    // otherwise raises this threshold as we scroll and strands freed images
    // in the decode workers' arenas. Respect an explicit operator setting.
    #[cfg(all(target_os = "linux", target_env = "gnu"))]
    if std::env::var_os("MALLOC_MMAP_THRESHOLD_").is_none()
        && !std::env::var("GLIBC_TUNABLES")
            .is_ok_and(|s| s.contains("glibc.malloc.mmap_threshold="))
    {
        // SAFETY: set a supported allocator parameter before starting workers.
        unsafe { libc::mallopt(libc::M_MMAP_THRESHOLD, 128 * 1024) };
    }

    logging::install_panic_hook();
    application()
        .with_assets(assets::AllAssets)
        .with_http_client(runtime::ImageClient::new())
        .run(move |cx| {
            init(cx);
            settings::AppSettings::init(cx);
            fonts::init(cx);

            // Lemon draws its own frame: the headers drag the window and the
            // window buttons sit in the top trailing corner.
            let look = settings::AppSettings::get(cx).look();
            let options = WindowOptions {
                window_min_size: Some(size(px(880.), px(560.))),
                window_decorations: Some(WindowDecorations::Client),
                window_background: design::backdrop(look),
                ..TitleBar::window_options()
            };
            // The library root fills the window with its opaque background,
            // which would hide the compositor's blur; Lemon paints its own
            // frost, so the root stays clear.
            let window = cx.open_window(options, move |window, cx| {
                window
                    .observe_window_appearance(|window, cx| {
                        settings::AppSettings::follow_system(cx, window.appearance())
                    })
                    .detach();
                let lemon = cx.new(|cx| Lemon::new(window, cx, log_override));
                cx.new(|cx| base::Root::new(lemon, window, cx).bg(transparent_black()))
            });
            cx.spawn(async move |cx| {
                if let Err(error) = window.await {
                    logging::fatal(format_args!("couldn't open the main window: {error:#}"));
                    cx.update(|cx| cx.quit());
                }
            })
            .detach();
        });
    Ok(())
}
