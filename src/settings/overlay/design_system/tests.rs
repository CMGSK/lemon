use std::sync::Arc;

use gpui_kit::base::Root;
use gpui_kit::test::TestWindowExt as _;
use gpui_kit::{
    AnyWindowHandle, AppContext as _, Context, HeadlessAppContext, Hsla, InteractiveElement as _,
    IntoElement, Modifiers, ParentElement as _, Render, StatefulInteractiveElement as _,
    Styled as _, TestAppContext, VisualTestContext, Window, assets, div, platform, px, size,
};

use super::sections;
use crate::settings::{AppSettings, ThemeChoice};
use lemon_theme::tokens::Tokens;

struct Page {
    query: &'static str,
}

impl Render for Page {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let sheet = Hsla {
            a: 1.,
            ..Tokens::get(cx).sheet
        };
        div()
            .id("page")
            .size_full()
            .p(px(30.))
            .bg(sheet)
            .overflow_y_scroll()
            .children(sections(self.query, window, cx))
    }
}

fn open<'a>(query: &'static str, cx: &'a mut TestAppContext) -> &'a mut VisualTestContext {
    cx.update(|cx| {
        gpui_kit::init(cx);
        AppSettings::default().install(cx);
    });
    let (_, cx) = cx.add_window_view(|window, cx| {
        let page = cx.new(|_| Page { query });
        Root::new(page, window, cx)
    });
    cx.simulate_resize(size(px(740.), px(6000.)));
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
fn a_group_folds_and_opens_again(cx: &mut TestAppContext) {
    let cx = open("", cx);
    assert!(cx.debug_bounds("design-primary").is_some());
    click("design-Buttons", cx);
    assert!(cx.debug_bounds("design-primary").is_none());
    assert!(cx.debug_bounds("design-mute").is_some());
    click("design-Buttons", cx);
    assert!(cx.debug_bounds("design-primary").is_some());
}

#[gpui_kit::test]
fn searching_shows_only_the_groups_that_match(cx: &mut TestAppContext) {
    let cx = open("radio", cx);
    assert!(cx.debug_bounds("design-Choices").is_some());
    assert!(cx.debug_bounds("design-Buttons").is_none());
}

#[gpui_kit::test]
fn the_example_dialog_closes_with_escape(cx: &mut TestAppContext) {
    let cx = open("dialog", cx);
    click("design-dialog-open", cx);
    assert!(cx.debug_bounds("design-dialog-cancel").is_some());
    cx.simulate_keystrokes("escape");
    draw(cx);
    assert!(cx.debug_bounds("design-dialog-cancel").is_none());
}

#[test]
#[ignore = "writes pictures to LEMON_SHOTS"]
fn pictures() {
    let folder = std::env::var("LEMON_SHOTS").unwrap();
    for (name, theme) in [("dark", ThemeChoice::Dark), ("light", ThemeChoice::Light)] {
        for query in [
            "button", "choices", "slider", "messages", "cards", "avatars", "palette", "badge",
            "search",
        ] {
            let mut cx = HeadlessAppContext::with_platform(
                platform::current_platform(true).text_system(),
                Arc::new(assets::AllAssets),
                platform::current_headless_renderer,
            );
            cx.update(|cx| {
                gpui_kit::init(cx);
                lemon_theme::fonts::init(cx);
                AppSettings::default().install(cx);
                AppSettings::update(cx, |settings| settings.theme = theme);
            });
            let window: AnyWindowHandle = cx
                .open_window(size(px(760.), px(1300.)), |window, cx| {
                    let page = cx.new(|_| Page { query });
                    cx.new(|cx| Root::new(page, window, cx))
                })
                .unwrap()
                .into();
            for _ in 0..3 {
                cx.update_window(window, |_, window, cx| window.render_frame(cx))
                    .unwrap();
            }
            let picture = cx.capture_screenshot(window).unwrap();
            picture
                .save(format!("{folder}/{name}-{query}.png"))
                .unwrap();
        }
    }
}
