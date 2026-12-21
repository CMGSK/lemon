use std::sync::Arc;

use gpui_kit::base::Root;
use gpui_kit::test::TestWindowExt as _;
use gpui_kit::{
    AnyWindowHandle, App, AppContext as _, Context, Entity, HeadlessAppContext, Modifiers,
    TestAppContext, VisualTestContext, Window, assets, platform, px, size,
};

use super::{Page, SettingsOverlay};
use crate::auth::sign_out_button::SignOutButton;
use crate::chat::Author;
use crate::settings::{AppSettings, Settings, ThemeChoice};
use fluxer_model::UserId;
use lemon_theme::tokens::Mode;

fn overlay(page: Page, window: &mut Window, cx: &mut App) -> Entity<SettingsOverlay> {
    let user = Author {
        id: UserId::new(1),
        name: "Lemon".into(),
        avatar: None,
    };
    let sign_out = cx.new(|_| SignOutButton::default());
    let focus = cx.focus_handle();
    cx.new(|cx| SettingsOverlay::new(focus, user, sign_out, None, page, window, cx))
}

fn open(page: Page, settings: Settings, cx: &mut TestAppContext) -> &mut VisualTestContext {
    cx.update(|cx| {
        gpui_kit::init(cx);
        AppSettings::default().install(cx);
        AppSettings::update(cx, |current| *current = settings);
    });
    let (_, cx) = cx.add_window_view(|window, cx: &mut Context<Root>| {
        let overlay = overlay(page, window, cx);
        Root::new(overlay, window, cx)
    });
    cx.simulate_resize(size(px(1100.), px(1600.)));
    draw(cx);
    cx
}

fn draw(cx: &mut VisualTestContext) {
    cx.update(|window, cx| window.draw(cx).clear(cx));
}

fn click(selector: &'static str, cx: &mut VisualTestContext) {
    let at = cx.debug_bounds(selector).unwrap().center();
    cx.simulate_click(at, Modifiers::default());
    draw(cx);
}

#[gpui_kit::test]
fn the_theme_list_follows_the_mode_and_asks_only_for_system(cx: &mut TestAppContext) {
    let dark = Settings {
        theme: ThemeChoice::Dark,
        ..Settings::default()
    };
    let cx = open(Page::Appearance, dark, cx);
    assert!(cx.debug_bounds("theme-picker-mode-0").is_none());

    click("settings-theme-mode-1", cx);
    click("theme-card-Gruvbox Hard", cx);
    cx.update(|_, cx| {
        let settings = AppSettings::get(cx);
        assert_eq!(settings.mode(), Mode::Light);
        assert_eq!(
            settings.light_theme,
            lemon_theme::tokens::LightTheme::GruvboxHard
        );
        assert_eq!(settings.dark_theme, Settings::default().dark_theme);
    });

    click("settings-theme-mode-0", cx);
    assert!(cx.debug_bounds("theme-picker-mode-0").is_some());
}

#[gpui_kit::test]
fn smooth_scrolling_is_off_limits_without_animations(cx: &mut TestAppContext) {
    let cx = open(Page::Appearance, Settings::default(), cx);
    click("settings-animations", cx);
    click("settings-smooth-scroll", cx);
    cx.update(|_, cx| assert!(AppSettings::get(cx).smooth_scroll));

    click("settings-animations", cx);
    click("settings-smooth-scroll", cx);
    cx.update(|_, cx| assert!(!AppSettings::get(cx).smooth_scroll));
}

#[gpui_kit::test]
fn a_screen_share_preset_sets_resolution_and_frame_rate(cx: &mut TestAppContext) {
    let cx = open(Page::ScreenShare, Settings::default(), cx);
    click("stream-preset-0", cx);
    cx.update(|_, cx| {
        let stream = AppSettings::get(cx).stream;
        assert_eq!(stream.resolution, lemon_video::Resolution::P720);
        assert_eq!(stream.frame_rate, lemon_video::FrameRate::Fps60);
    });
}

#[test]
#[ignore = "writes pictures to LEMON_SHOTS"]
fn pictures() {
    let folder = std::env::var("LEMON_SHOTS").unwrap();
    let pages = [
        (Page::Profile, "profile"),
        (Page::Appearance, "appearance"),
        (Page::Voice, "voice"),
        (Page::ScreenShare, "screen-share"),
        (Page::Links, "links"),
        (Page::Advanced, "advanced"),
    ];
    for (theme_name, theme) in [
        ("dark", ThemeChoice::Dark),
        ("light", ThemeChoice::Light),
        ("system", ThemeChoice::System),
    ] {
        for (page, name) in pages {
            let mut cx = HeadlessAppContext::with_platform(
                platform::current_platform(true).text_system(),
                Arc::new(assets::AllAssets),
                platform::current_headless_renderer,
            );
            cx.update(|cx| {
                gpui_kit::init(cx);
                lemon_theme::fonts::init(cx);
                AppSettings::default().install(cx);
                AppSettings::update(cx, |settings| {
                    settings.animations = false;
                    settings.theme = theme;
                    settings.glass = false;
                });
            });
            let window: AnyWindowHandle = cx
                .open_window(size(px(1100.), px(1000.)), |window, cx| {
                    let overlay = overlay(page, window, cx);
                    cx.new(|cx| Root::new(overlay, window, cx))
                })
                .unwrap()
                .into();
            for _ in 0..3 {
                std::thread::sleep(std::time::Duration::from_millis(150));
                cx.run_until_parked();
                cx.update_window(window, |_, window, cx| window.render_frame(cx))
                    .unwrap();
            }
            let picture = cx.capture_screenshot(window).unwrap();
            picture
                .save(format!("{folder}/{theme_name}-{name}.png"))
                .unwrap();
        }
    }
}
